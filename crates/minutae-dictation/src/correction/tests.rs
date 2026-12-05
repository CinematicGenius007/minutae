use super::*;

/// (inserted text, user's edit, expected candidates).
/// Expected: "" for none, "S:phrase" for a spelling, "R:heard=>phrase" for a
/// replacement, several joined with " | ".
const CASES: &[(&str, &str, &str)] = &[
    // --- Case-only changes with unusual casing become spellings.
    (
        "we track it in posthog",
        "we track it in PostHog",
        "S:PostHog",
    ),
    ("Posthog is down.", "PostHog is down.", "S:PostHog"),
    (
        "Ship it to posthog, then relax.",
        "Ship it to PostHog, then relax.",
        "S:PostHog",
    ),
    (
        "open posthog's dashboard",
        "open PostHog's dashboard",
        "S:PostHog",
    ),
    (
        "the posthog dashboard is slow",
        "The PostHog dashboard is slow",
        "S:PostHog",
    ),
    ("it's on ios now", "it's on iOS now", "S:iOS"),
    ("store it in aws", "store it in AWS", "S:AWS"),
    (
        "open the macos settings",
        "open the macOS settings",
        "S:macOS",
    ),
    ("my iphone died", "my iPhone died", "S:iPhone"),
    ("the code is on gitlab", "the code is on GitLab", "S:GitLab"),
    ("send the pdf please", "send the PDF please", "S:PDF"),
    (
        "it runs in github actions",
        "it runs in GitHub Actions",
        "S:GitHub Actions",
    ),
    ("ask about youtube", "ask about YouTube", "S:YouTube"),
    ("we pay with paypal", "we pay with PayPal", "S:PayPal"),
    (
        "log it in hubspot today",
        "log it in HubSpot today",
        "S:HubSpot",
    ),
    ("an sqlite database", "an SQLite database", "S:SQLite"),
    (
        "written in javascript",
        "written in JavaScript",
        "S:JavaScript",
    ),
    ("export as json", "export as JSON", "S:JSON"),
    // --- Spacing changes: words joined or split into a name.
    (
        "we track it in post hog",
        "we track it in PostHog",
        "S:PostHog",
    ),
    ("built with swift ui", "built with SwiftUI", "S:SwiftUI"),
    ("push it to git hub", "push it to GitHub", "S:GitHub"),
    (
        "it runs in git hub actions",
        "it runs in GitHub Actions",
        "S:GitHub Actions",
    ),
    ("we use type script", "we use TypeScript", "S:TypeScript"),
    (
        "query it with graph ql",
        "query it with GraphQL",
        "S:GraphQL",
    ),
    ("store it in mongo d b", "store it in MongoDB", "S:MongoDB"),
    ("the next js app", "the Next.js app", "S:Next.js"),
    ("write it in fast api", "write it in FastAPI", "S:FastAPI"),
    ("use chat gpt for that", "use ChatGPT for that", "S:ChatGPT"),
    ("we use lang chain", "we use LangChain", "S:LangChain"),
    (
        "deploy with terra form",
        "deploy with Terraform",
        "S:Terraform",
    ),
    ("talk to sales force", "talk to Salesforce", "S:Salesforce"),
    (
        "we use whisper cpp here",
        "we use whisper.cpp here",
        "S:whisper.cpp",
    ),
    (
        "call it via the open ai sdk",
        "call it via the OpenAI SDK",
        "S:OpenAI SDK",
    ),
    (
        "we moved to tail wind",
        "we moved to Tailwind",
        "S:Tailwind",
    ),
    ("the word press site", "the WordPress site", "S:WordPress"),
    // --- Misspelt names: spelling when cleanup can fix it alone.
    (
        "deploy to kubernetis today",
        "deploy to Kubernetes today",
        "S:Kubernetes",
    ),
    (
        "run postgress locally",
        "run Postgres locally",
        "S:Postgres",
    ),
    ("cache it in reddis", "cache it in Redis", "S:Redis"),
    ("check grafanna", "check Grafana", "S:Grafana"),
    (
        "alerts from promethius",
        "alerts from Prometheus",
        "S:Prometheus",
    ),
    ("open minutiae now", "open Minutae now", "S:Minutae"),
    ("ask aiush to review", "ask Ayush to review", "S:Ayush"),
    (
        "call the anthropik api now",
        "call the Anthropic API now",
        "S:Anthropic API",
    ),
    (
        "hi kubernetis and postgress fans",
        "hi Kubernetes and Postgres fans",
        "S:Kubernetes | S:Postgres",
    ),
    (
        "deploy to kubernetis and kubernetis",
        "deploy to Kubernetes and Kubernetes",
        "S:Kubernetes",
    ),
    (
        "the elastik search cluster",
        "the Elasticsearch cluster",
        "S:Elasticsearch",
    ),
    // --- Misspelt names cleanup cannot reach alone: replacements.
    (
        "ask olama to summarise",
        "ask Ollama to summarise",
        "R:olama=>Ollama",
    ),
    ("send it to claud", "send it to Claude", "R:claud=>Claude"),
    (
        "parse the jason file",
        "parse the JSON file",
        "R:jason=>JSON",
    ),
    ("deploy on versal", "deploy on Vercel", "R:versal=>Vercel"),
    (
        "we moved to super base",
        "we moved to Supabase",
        "R:super base=>Supabase",
    ),
    (
        "put it behind engine x",
        "put it behind nginx",
        "R:engine x=>nginx",
    ),
    (
        "stream it through cafka",
        "stream it through Kafka",
        "R:cafka=>Kafka",
    ),
    ("a jango view", "a Django view", "R:jango=>Django"),
    (
        "import num pie first",
        "import NumPy first",
        "R:num pie=>NumPy",
    ),
    (
        "train it with pie torch",
        "train it with PyTorch",
        "R:pie torch=>PyTorch",
    ),
    (
        "ping zaria about it",
        "ping Zariya about it",
        "R:zaria=>Zariya",
    ),
    (
        "we use my sequel here",
        "we use MySQL here",
        "R:my sequel=>MySQL",
    ),
    ("run it on cooper netties", "run it on Kubernetes", ""),
    // --- Nothing changed, or nothing to compare.
    ("hello world", "hello world", ""),
    ("", "", ""),
    ("", "PostHog", ""),
    ("posthog", "", ""),
    ("   ", "PostHog", ""),
    // --- Punctuation-only and sentence-case edits.
    ("hello world", "Hello, world.", ""),
    ("lets go", "let's go", ""),
    ("its fine", "it's fine", ""),
    ("well i dont know", "Well, I don't know.", ""),
    ("yes no maybe", "yes; no; maybe!", ""),
    ("the build is green", "The build is green.", ""),
    ("slack me later", "Slack me later", ""),
    ("i use slack daily", "I use Slack daily", ""),
    ("ok. the build passed", "Ok. The build passed.", ""),
    ("so what", "So what?", ""),
    ("one thing (maybe two)", "one thing, maybe two", ""),
    ("check the tauri docs", "check the Tauri docs", ""),
    ("meet in microsoft teams", "meet in Microsoft Teams", ""),
    ("run it on google cloud", "run it on Google Cloud", ""),
    ("we use PostHog", "we use posthog", ""),
    ("this is very important", "this is VERY IMPORTANT", ""),
    ("do it now", "do it NOW", ""),
    ("e mail me", "email me", ""),
    ("every day i ship", "everyday i ship", ""),
    ("see you any more", "see you anymore", ""),
    ("the note book is full", "the notebook is full", ""),
    ("we set up the repo", "we setup the repo", ""),
    // --- Deleted sentences and words.
    ("send the report. then call bob.", "send the report.", ""),
    ("so the build broke", "the build broke", ""),
    ("we should really ship it", "we should ship it", ""),
    ("posthog is great. kubernetis too.", "posthog is great.", ""),
    ("please please send it", "please send it", ""),
    ("the the build", "the build", ""),
    ("thanks a lot bob", "thanks bob", ""),
    // --- Added words.
    ("ship it", "ship it today", ""),
    ("call bob", "please call bob", ""),
    ("the build broke", "the build broke again last night", ""),
    ("send it", "send it to PostHog", ""),
    ("deploy now", "deploy to Kubernetes now", ""),
    ("we use it", "we use it in GitHub Actions", ""),
    // --- Synonyms and ordinary word swaps.
    ("a big change", "a large change", ""),
    ("it was quick", "it was fast", ""),
    ("start the job", "begin the job", ""),
    ("buy milk later", "purchase milk later", ""),
    ("the car is red", "the automobile is red", ""),
    ("get the file", "fetch the file", ""),
    ("I think so", "I believe so", ""),
    ("that was very good", "that was excellent", ""),
    ("a small bug", "a tiny bug", ""),
    ("we need to talk", "we have to talk", ""),
    ("the house is huge", "the house is enormous", ""),
    ("show me the data", "display the data", ""),
    ("pick an option", "choose an option", ""),
    ("the results are good", "the outcomes are good", ""),
    // --- Homophones and common-word fixes are not learned.
    ("their going home", "they're going home", ""),
    ("there car is new", "their car is new", ""),
    ("to much work", "too much work", ""),
    ("we accept all but one", "we except all but one", ""),
    ("write the code", "right the code", ""),
    ("put it in nation", "put it in Notion", ""),
    ("check the prism schema", "check the Prisma schema", ""),
    ("pick option", "pick Notion", ""),
    ("ask in slick", "ask in Slack", ""),
    ("the motion passed", "the Notion passed", ""),
    ("good postures help", "good Postgres help", ""),
    ("the teh build", "the the build", ""),
    ("teh build broke", "the build broke", ""),
    ("recieve it today", "receive it today", ""),
    ("the adress is wrong", "the address is wrong", ""),
    ("definately ship it", "definitely ship it", ""),
    // --- Numbers, dates and times.
    ("meet at five", "meet at 5", ""),
    ("twenty five people came", "25 people came", ""),
    ("call at five pm", "call at 5 PM", ""),
    ("two thousand users", "2,000 users", ""),
    ("call me at 5", "call me at five", ""),
    ("the first item", "the 1st item", ""),
    ("ten percent off", "10% off", ""),
    ("version two ships", "version 2 ships", ""),
    ("it costs 5 dollars", "it costs $5", ""),
    ("1,000 users signed up", "1000 users signed up", ""),
    ("on march third", "on March 3rd", ""),
    ("see you monday", "see you Monday", ""),
    ("due jan five", "due January 5", ""),
    ("meet tomorrow then", "meet on Tuesday then", ""),
    ("meet at noon", "meet at 12:00", ""),
    ("ship in q three", "ship in Q3", ""),
    ("it was twenty-five", "it was 25", ""),
    ("the 3rd of may", "May 3", ""),
    ("at ten thirty", "at 10:30", ""),
    ("we hit 2k users", "we hit 2,000 users", ""),
    // --- Rephrasing and rewrites (more than half changed).
    ("can you send me the file", "please send the file", ""),
    ("I was wondering if you could help", "could you help", ""),
    ("the meeting got moved", "we moved the meeting", ""),
    ("kubernetis is great", "I love Kubernetes", ""),
    ("import num pie", "import NumPy", ""),
    ("posthog", "Mixpanel", ""),
    (
        "talk to kay bee are net ease team",
        "talk to Kubernetes team",
        "",
    ),
    ("let us ship it tomorrow", "we ship tomorrow", ""),
    ("this does not work at all", "broken", ""),
    // --- Too many words in one change.
    ("we use the a b c d test", "we use the ABCD test", ""),
    (
        "ask the cube are net ease folks today please",
        "ask the Kubernetes folks today please",
        "",
    ),
    // --- Unrelated swaps fail the similarity check.
    ("deploy on vercel", "deploy on Netlify", ""),
    ("we use postgres", "we use MySQL", ""),
    ("ask claude", "ask ChatGPT", ""),
    ("use kafka there", "use RabbitMQ there", ""),
    ("ping jenkins now", "ping CircleCI now", ""),
    ("the kotlin app", "the Swift app", ""),
    ("move to supabase", "move to Firebase", ""),
    ("a nuxt app", "a SvelteKit app", ""),
    ("call ayush today", "call Priya today", ""),
    ("ask zariya", "ask Siobhan", ""),
];

fn describe(found: &[CorrectionCandidate]) -> String {
    found
        .iter()
        .map(|c| match (&c.kind, &c.heard) {
            (CorrectionKind::Spelling, _) => format!("S:{}", c.phrase),
            (CorrectionKind::Replacement, Some(heard)) => format!("R:{heard}=>{}", c.phrase),
            (CorrectionKind::Replacement, None) => format!("R:?=>{}", c.phrase),
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn edit_table() {
    assert!(CASES.len() >= 150, "{} cases", CASES.len());
    let failures: Vec<String> = CASES
        .iter()
        .filter_map(|(original, edited, expected)| {
            let got = describe(&detect_corrections(original, edited));
            (got != *expected)
                .then(|| format!("{original:?} -> {edited:?}: expected {expected:?}, got {got:?}"))
        })
        .collect();
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// Heard → wanted pairs that pass every other rule, so only spelling
/// similarity decides. `true`: a misrecognition worth learning. `false`: the
/// user swapped one name for another. The threshold must keep every `true`
/// and drop every `false`.
const SIMILARITY_SET: &[(&str, &str, bool)] = &[
    ("kubernetis", "Kubernetes", true),
    ("postgress", "Postgres", true),
    ("reddis", "Redis", true),
    ("grafanna", "Grafana", true),
    ("promethius", "Prometheus", true),
    ("minutiae", "Minutae", true),
    ("aiush", "Ayush", true),
    ("olama", "Ollama", true),
    ("claud", "Claude", true),
    ("jason", "JSON", true),
    ("versal", "Vercel", true),
    ("super base", "Supabase", true),
    ("engine x", "nginx", true),
    ("cafka", "Kafka", true),
    ("jango", "Django", true),
    ("num pie", "NumPy", true),
    ("pie torch", "PyTorch", true),
    ("zaria", "Zariya", true),
    ("my sequel", "MySQL", true),
    ("elastik search", "Elasticsearch", true),
    ("vercel", "Netlify", false),
    ("postgres", "MySQL", false),
    ("claude", "ChatGPT", false),
    ("kafka", "RabbitMQ", false),
    ("jenkins", "CircleCI", false),
    ("kotlin", "Swift", false),
    ("supabase", "Firebase", false),
    ("nuxt", "SvelteKit", false),
    ("ayush", "Priya", false),
    ("zariya", "Siobhan", false),
    ("posthog", "Mixpanel", false),
    ("cooper netties", "Kubernetes", false),
];

#[test]
fn similarity_threshold_separates_the_measured_set() {
    let score = |heard: &str, wanted: &str| similarity(&squash(heard), &squash(wanted));
    let lowest_true = SIMILARITY_SET
        .iter()
        .filter(|(_, _, learn)| *learn)
        .map(|(h, w, _)| score(h, w))
        .fold(f32::MAX, f32::min);
    let highest_false = SIMILARITY_SET
        .iter()
        .filter(|(_, _, learn)| !*learn)
        .map(|(h, w, _)| score(h, w))
        .fold(f32::MIN, f32::max);
    assert!(
        highest_false < MIN_SIMILARITY && MIN_SIMILARITY <= lowest_true,
        "false max {highest_false:.3}, threshold {MIN_SIMILARITY}, true min {lowest_true:.3}"
    );
}

#[test]
fn unusual_casing_rules() {
    for word in ["PostHog", "iPhone", "macOS", "AWS", "PDF", "GitHub"] {
        assert!(unusual_casing(word), "{word}");
    }
    for word in ["Slack", "slack", "Kubernetes", "I", "A", "ABSOLUTELY"] {
        assert!(!unusual_casing(word), "{word}");
    }
}

#[test]
fn long_texts_are_skipped() {
    let original = "word ".repeat(MAX_TEXT_WORDS + 1) + "posthog";
    let edited = "word ".repeat(MAX_TEXT_WORDS + 1) + "PostHog";
    assert!(detect_corrections(&original, &edited).is_empty());
}

/// Prints each similarity in the measured set (run with --nocapture).
#[test]
fn similarity_report() {
    for (heard, wanted, learn) in SIMILARITY_SET {
        let value = similarity(&squash(heard), &squash(wanted));
        println!("{value:.3} {learn:5} {heard} -> {wanted}");
    }
}

#[test]
fn reverts_find_learned_fixes_the_user_changed_back() {
    let learned: Vec<String> = ["PostHog", "Kube", "GitHub Actions", "Tauri"]
        .map(String::from)
        .to_vec();
    let reverted = |original: &str, edited: &str| detect_reverts(original, edited, &learned);

    // Changed back to the heard words, an ordinary word, or other capitals.
    assert_eq!(
        reverted(
            "ship the PostHog funnel today",
            "ship the post hog funnel today"
        ),
        ["PostHog"]
    );
    assert_eq!(
        reverted(
            "restart the Kube cluster now",
            "restart the cube cluster now"
        ),
        ["Kube"]
    );
    assert_eq!(
        reverted("PostHog is down again.", "Posthog is down again."),
        ["PostHog"]
    );
    assert_eq!(
        reverted(
            "we moved CI to GitHub Actions last week",
            "we moved CI to git hub actions last week"
        ),
        ["GitHub Actions"]
    );
    // Two in one edit, each once.
    assert_eq!(
        reverted(
            "Tauri builds and PostHog events and PostHog again, then lunch and a long walk",
            "tory builds and post hog events and PostHog again, then lunch and a long walk"
        ),
        ["PostHog", "Tauri"]
    );

    // Not a revert: kept, punctuation only, deleted, or a different edit nearby.
    for (original, edited) in [
        ("ship the PostHog funnel", "ship the PostHog funnel"),
        ("ship the PostHog funnel", "ship the PostHog funnel!"),
        ("ship the PostHog funnel today", "ship the funnel today"),
        (
            "ship the PostHog funnel today",
            "ship the PostHog dashboard today",
        ),
        ("ask GitHub about it today", "ask GitLab about it today"),
    ] {
        assert!(
            reverted(original, edited).is_empty(),
            "{original} -> {edited}"
        );
    }
    // A rewrite says nothing about the learned word.
    assert!(reverted("PostHog is down", "everything is fine now").is_empty());
    assert!(detect_reverts("PostHog is down", "post hog is down", &[]).is_empty());
}

#[test]
fn lessons_carry_candidates_labels_and_reverts() {
    let learned = vec!["PostHog".to_string()];
    let lessons = lessons_from_edit(
        "Deploy on versal tonight",
        "Deploy on Vercel tonight",
        &learned,
    );
    assert!(lessons.reverted.is_empty());
    assert_eq!(
        lessons
            .candidates
            .iter()
            .map(candidate_label)
            .collect::<Vec<_>>(),
        ["versal \u{2192} Vercel"]
    );

    let spelling = lessons_from_edit("we track it in post hog", "we track it in PostHog", &[]);
    assert_eq!(
        spelling
            .candidates
            .iter()
            .map(candidate_label)
            .collect::<Vec<_>>(),
        ["PostHog"]
    );

    let back = lessons_from_edit(
        "ship the PostHog funnel today",
        "ship the post hog funnel today",
        &learned,
    );
    assert!(back.candidates.is_empty());
    assert_eq!(back.reverted, ["PostHog"]);

    assert_eq!(
        lessons_from_edit("same text", "same text", &learned),
        EditLessons::default()
    );
}
