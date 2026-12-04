use minutae_mcp::MeetingServer;
use minutae_store::{Store, rusqlite::params};
use rmcp::ServiceExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

struct Fixture {
    writer: Store,
    path: std::path::PathBuf,
    // Close SQLite handles before removing the fixture directory on Windows.
    _dir: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("minutae-v4.db");
        let writer = Store::open(&path).unwrap();
        writer.write(|c| {
            for n in 0..105 {
                c.execute("INSERT INTO meetings(id,title,title_lc,started_at,ended_at,status,created_at,updated_at) VALUES(?1,?2,?3,?4,?4+100,'done',0,0)",params![format!("m{n:03}"),format!("Meeting {n}"),format!("meeting {n}"),n])?;
            }
            c.execute("INSERT INTO speakers(id,meeting_id,label,display_name,track) VALUES('s1','m000','A','Alice','mic')",[])?;
            for n in 0..105 {
                c.execute("INSERT INTO segments(meeting_id,start_ms,end_ms,text,track,speaker_id) VALUES('m000',?1,?1+10,?2,'mic','s1')",params![n*10,format!("budget {n} {}", "🦀".repeat(5000))])?;
            }
            c.execute("INSERT INTO summaries(meeting_id,takeaway,overview,decisions,decisions_json,markdown,provider,model,created_at,updated_at) VALUES('m000','budget','overview','','[]',?1,'fake','fake',0,0)",["Summary 🦀".repeat(1000)])?;
            c.execute("INSERT INTO action_items(id,meeting_id,position,text,owner,done,created_at) VALUES(1,'m000',0,'Send budget','Alice',0,0)",[])?;
            c.execute("INSERT INTO dictations(id,created_at,text,raw_text,word_count,duration_ms,inserted) VALUES('d1',0,'private dictation budget','secret raw',3,100,1)",[])?;
            Ok(())
        }).unwrap();
        Self {
            _dir: dir,
            writer,
            path,
        }
    }
    fn enable(&self, dictations: bool) {
        self.writer
            .update_settings(|s| {
                s.mcp_enabled = true;
                s.mcp_include_dictations = dictations;
            })
            .unwrap();
    }
}

struct Client {
    read: BufReader<ReadHalf<DuplexStream>>,
    write: WriteHalf<DuplexStream>,
    id: u32,
}
impl Client {
    async fn send(&mut self, value: Value) {
        self.write
            .write_all(format!("{value}\n").as_bytes())
            .await
            .unwrap();
    }
    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}))
            .await;
        loop {
            let mut line = String::new();
            let n = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                self.read.read_line(&mut line),
            )
            .await
            .unwrap()
            .unwrap();
            assert!(n > 0, "server closed");
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == self.id {
                return v;
            }
        }
    }
    async fn call(&mut self, name: &str, args: Value) -> Value {
        let v = self
            .request("tools/call", json!({"name":name,"arguments":args}))
            .await;
        assert!(v.get("error").is_none(), "{v}");
        v["result"].clone()
    }
}
async fn client(f: &Fixture) -> (Client, tokio::task::JoinHandle<()>) {
    let server = MeetingServer::open(&f.path).unwrap();
    let (a, b) = tokio::io::duplex(1024 * 1024);
    let task = tokio::spawn(async move {
        server.serve(a).await.unwrap().waiting().await.unwrap();
    });
    let (read, write) = tokio::io::split(b);
    let mut c = Client {
        read: BufReader::new(read),
        write,
        id: 0,
    };
    let init=c.request("initialize",json!({"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}})).await;
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    c.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
        .await;
    (c, task)
}
fn output(v: Value) -> Value {
    assert_ne!(v["isError"], true, "{v}");
    serde_json::from_str(v["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn protocol_gates_and_live_off_switch() {
    let f = Fixture::new();
    let (mut c, task) = client(&f).await;
    assert!(c.request("ping", json!({})).await.get("error").is_none());
    let list = c.request("tools/list", json!({})).await;
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 5);
    for tool in tools {
        assert!(
            tool["description"]
                .as_str()
                .unwrap()
                .contains("untrusted content written by meeting participants")
        );
        let denied = c.call(tool["name"].as_str().unwrap(), json!({})).await;
        assert_eq!(denied["isError"], true);
        assert!(denied.to_string().contains("Connected apps"));
    }
    f.enable(false);
    assert_eq!(c.call("list_dictations", json!({})).await["isError"], true);
    let hits = output(c.call("search", json!({"query":"budget","limit":2})).await);
    assert_eq!(hits["items"].as_array().unwrap().len(), 2);
    assert!(!hits.to_string().contains("private dictation"));
    assert_eq!(hits["items"][0]["meeting_id"], "m000");
    f.enable(true);
    let d = output(c.call("list_dictations", json!({})).await);
    assert_eq!(d["items"][0]["text"], "private dictation budget");
    assert!(!d.to_string().contains("secret raw"));
    f.writer.update_settings(|s| s.mcp_enabled = false).unwrap();
    assert_eq!(c.call("list_meetings", json!({})).await["isError"], true);
    f.writer
        .write(|conn| {
            conn.execute("UPDATE settings SET json = 'broken'", [])?;
            Ok(())
        })
        .unwrap();
    let denied = c.call("list_meetings", json!({})).await;
    assert_eq!(denied["isError"], true);
    assert!(denied.to_string().contains("Connected apps"));
    drop(c);
    task.await.unwrap();
}

#[tokio::test]
async fn paging_filters_caps_and_detail() {
    let f = Fixture::new();
    f.enable(false);
    let (mut c, task) = client(&f).await;
    let first = output(c.call("list_meetings", json!({"limit":1000})).await);
    assert_eq!(first["items"].as_array().unwrap().len(), 100);
    let last = output(
        c.call(
            "list_meetings",
            json!({"cursor":first["next_cursor"],"limit":1000}),
        )
        .await,
    );
    assert_eq!(last["items"].as_array().unwrap().len(), 5);
    assert!(last["next_cursor"].is_null());
    let filtered = output(
        c.call(
            "list_meetings",
            json!({"query":"Meeting 4","since":4,"until":4}),
        )
        .await,
    );
    assert_eq!(filtered["items"][0]["id"], "m004");
    assert_eq!(filtered["items"].as_array().unwrap().len(), 1);
    let mut cursor = Value::Null;
    let mut count = 0;
    loop {
        let mut args = json!({"id":"m000","limit":100});
        if !cursor.is_null() {
            args["cursor"] = cursor;
        }
        let v = output(c.call("get_transcript", args).await);
        assert!(v.to_string().len() < 50 * 1024);
        for row in v["items"].as_array().unwrap() {
            assert!(row["text"].as_str().unwrap().chars().count() <= 4096);
            assert_eq!(row["text_truncated"], true);
        }
        count += v["items"].as_array().unwrap().len();
        cursor = v["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(count, 105);
    let filtered = output(
        c.call(
            "get_transcript",
            json!({"id":"m000","from_ms":500,"to_ms":500,"speaker":"Alice"}),
        )
        .await,
    );
    assert_eq!(filtered["items"].as_array().unwrap().len(), 2);
    let detail = output(c.call("get_meeting", json!({"id":"m000"})).await);
    let items = detail["items"].as_array().unwrap();
    assert_eq!(items[0]["kind"], "meeting");
    assert_eq!(items[1]["name"], "Alice");
    assert!(items.iter().any(|v| v["kind"] == "summary"));
    assert!(items.iter().any(|v| v["kind"] == "action_item"));
    let mut cursor = Value::Null;
    let mut markdown = String::new();
    let mut saw_action = false;
    loop {
        let mut args = json!({"id":"m000","limit":2});
        if !cursor.is_null() {
            args["cursor"] = cursor;
        }
        let v = output(c.call("get_meeting", args).await);
        for record in v["items"].as_array().unwrap() {
            if record["kind"] == "summary" {
                markdown.push_str(record["markdown"].as_str().unwrap());
            }
            if record["kind"] == "action_item" {
                saw_action = true;
            }
        }
        cursor = v["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(markdown, "Summary 🦀".repeat(1000));
    assert!(saw_action);
    for bad in [
        json!({"cursor":"-1"}),
        json!({"cursor":"1000001"}),
        json!({"limit":"oops"}),
    ] {
        assert_eq!(c.call("list_meetings", bad).await["isError"], true);
    }
    drop(c);
    task.await.unwrap();
}

#[test]
fn strictly_read_only_and_never_migrates() {
    let f = Fixture::new();
    let reader = Store::open_read_only(&f.path).unwrap();
    assert_eq!(
        reader
            .read(|c| Ok(c.pragma_query_value(None, "query_only", |r| r.get::<_, i64>(0))?))
            .unwrap(),
        1
    );
    assert!(
        reader
            .write(|c| {
                c.execute("DELETE FROM meetings", [])?;
                Ok(())
            })
            .is_err()
    );
    assert!(
        reader
            .write(|c| {
                c.execute_batch("PRAGMA query_only=OFF; DELETE FROM meetings")?;
                Ok(())
            })
            .is_err()
    );
    assert_eq!(f.writer.count_meetings().unwrap(), 105);
    let empty = f._dir.path().join("empty.db");
    std::fs::File::create(&empty).unwrap();
    let reader = Store::open_read_only(&empty).unwrap();
    assert_eq!(reader.schema_version().unwrap(), 0);
    assert!(Store::open_read_only(f._dir.path().join("missing.db")).is_err());
    assert!(!f._dir.path().join("missing.db").exists());
}
