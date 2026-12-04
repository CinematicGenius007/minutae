//! Translates raw platform error codes (macOS `OSStatus` / CoreAudio, Windows `HRESULT` /
//! WASAPI) into plain-language [`Failure`] messages that tell the user what to do.
//!
//! Raw codes belong in logs and diagnostics only — never in user-facing copy.

use crate::{Failure, FailureKind};

/// All macOS `OSStatus` / CoreAudio / Security / ScreenCaptureKit codes with dedicated copy.
pub const KNOWN_OS_STATUS_CODES: &[i32] = &[
    2003329396, // 'what' — kAudioHardwareUnspecifiedError
    560947818,  // '!obj' — kAudioHardwareBadObjectError
    561017449,  // '!pri' — insufficient priority / exclusive access
    560227702,  // '!dev' — kAudioHardwareBadDeviceError
    560492391,  // '!hog' — kAudioDevicePermissionsError (hog mode)
    560226676,  // '!dat' — kAudioDeviceUnsupportedFormatError
    1937010544, // 'stop' — kAudioHardwareNotRunningError
    1852797029, // 'nope' — kAudioHardwareIllegalOperationError / unsupported
    -50,        // paramErr
    -54,        // permErr
    -1743,      // errAEEventNotPermitted
    -3801,      // SCStreamErrorUserDeclined
    -10851,     // kAudioUnitErr_InvalidPropertyValue
    -10863,     // kAudioUnitErr_CannotDoInCurrentContext
    -10875,     // kAudioUnitErr_FailedInitialization
    -25293,     // errSecAuthFailed
    -25308,     // errSecInteractionNotAllowed
];

/// All Windows `HRESULT` / WASAPI codes with dedicated copy.
pub const KNOWN_HRESULTS: &[u32] = &[
    0x8889_0004, // AUDCLNT_E_DEVICE_INVALIDATED
    0x8889_0008, // AUDCLNT_E_UNSUPPORTED_FORMAT
    0x8889_000A, // AUDCLNT_E_DEVICE_IN_USE
    0x8889_0010, // AUDCLNT_E_SERVICE_NOT_RUNNING
    0x8889_0017, // AUDCLNT_E_CPUUSAGE_EXCEEDED
    0x8007_0005, // E_ACCESSDENIED
    0x8007_0490, // E_NOTFOUND / ERROR_NOT_FOUND
];

/// Maps a macOS `OSStatus` code to a plain-language [`Failure`].
/// Never embeds the numeric code or `"OSStatus"` in the user-facing message.
pub fn failure_for_os_status(status: i32) -> Failure {
    match status {
        // 'what' — kAudioHardwareUnspecifiedError (also returned by process taps when
        // System Audio Recording permission is missing or Core Audio is unhealthy).
        2003329396 => Failure {
            kind: FailureKind::Unavailable,
            message: "macOS audio ran into an unexpected error. Check System Settings → Privacy & Security → Screen & System Audio Recording, or reconnect your audio device and try again.".into(),
            fix: Some("Open System Settings".into()),
        },
        // '!obj' — kAudioHardwareBadObjectError
        560947818 => Failure {
            kind: FailureKind::Unavailable,
            message: "The audio device or stream is no longer available. Check your audio device in Settings and try again.".into(),
            fix: None,
        },
        // '!pri' — insufficient priority / another app owns the audio session
        561017449 => Failure {
            kind: FailureKind::PermissionDenied,
            message: "Another app has exclusive control of the audio device. Close the other audio app or switch devices and try again.".into(),
            fix: None,
        },
        // '!dev' — kAudioHardwareBadDeviceError
        560227702 => Failure {
            kind: FailureKind::Unavailable,
            message: "The selected audio device isn't available anymore. Reconnect it or choose another device in Settings.".into(),
            fix: None,
        },
        // '!hog' — kAudioDevicePermissionsError (hog mode)
        560492391 => Failure {
            kind: FailureKind::PermissionDenied,
            message: "Another app has locked the audio device in exclusive mode. Close that app or switch audio devices and try again.".into(),
            fix: None,
        },
        // '!dat' — kAudioDeviceUnsupportedFormatError
        560226676 => Failure {
            kind: FailureKind::Unavailable,
            message: "The audio device is using an unsupported format. Check its format in Audio MIDI Setup and try again.".into(),
            fix: None,
        },
        // 'stop' — kAudioHardwareNotRunningError
        1937010544 => Failure {
            kind: FailureKind::Unavailable,
            message: "The audio device stopped responding. Reconnect it or restart Minutae and try again.".into(),
            fix: None,
        },
        // 'nope' — kAudioHardwareIllegalOperationError / unsupported
        1852797029 => Failure {
            kind: FailureKind::Unavailable,
            message: "macOS couldn't start audio capture on this device. Choose a different audio device in Settings and try again.".into(),
            fix: None,
        },
        // Permission denied: permErr, errAEEventNotPermitted, SCStreamErrorUserDeclined
        -54 | -1743 | -3801 => Failure {
            kind: FailureKind::PermissionDenied,
            message: "Minutae doesn't have permission to capture audio. Allow it in System Settings → Privacy & Security and try again.".into(),
            fix: Some("Open System Settings".into()),
        },
        // Keychain auth / locked
        -25293 | -25308 => Failure {
            kind: FailureKind::PermissionDenied,
            message: "macOS Keychain blocked access. Unlock your login keychain and try again.".into(),
            fix: None,
        },
        // CoreAudio / AudioUnit initialization and parameter errors
        -50 | -10851 | -10863 | -10875 => Failure {
            kind: FailureKind::Unavailable,
            message: "macOS audio couldn't initialize the device. Reconnect your audio device or restart Minutae and try again.".into(),
            fix: None,
        },
        _ => Failure {
            kind: FailureKind::Unavailable,
            message: "macOS audio ran into an error. Reconnect your audio device or restart Minutae and try again.".into(),
            fix: None,
        },
    }
}

/// Maps a Windows `HRESULT` code to a plain-language [`Failure`].
/// Never embeds `"HRESULT"` or a hex code in the user-facing message.
pub fn failure_for_hresult(hr: u32) -> Failure {
    match hr {
        // AUDCLNT_E_DEVICE_INVALIDATED
        0x8889_0004 => Failure {
            kind: FailureKind::Unavailable,
            message: "The audio device was disconnected or changed. Check your microphone or speakers and try again.".into(),
            fix: None,
        },
        // AUDCLNT_E_UNSUPPORTED_FORMAT
        0x8889_0008 => Failure {
            kind: FailureKind::Unavailable,
            message: "The audio device is using an unsupported format. Check its format in Windows Sound settings and try again.".into(),
            fix: None,
        },
        // AUDCLNT_E_DEVICE_IN_USE
        0x8889_000A => Failure {
            kind: FailureKind::PermissionDenied,
            message: "Another app is using the audio device in exclusive mode. Close that app or disable exclusive mode in Windows Sound settings.".into(),
            fix: None,
        },
        // AUDCLNT_E_SERVICE_NOT_RUNNING
        0x8889_0010 => Failure {
            kind: FailureKind::Unavailable,
            message: "The Windows Audio service isn't running. Restart it in Windows Services and try again.".into(),
            fix: None,
        },
        // AUDCLNT_E_CPUUSAGE_EXCEEDED
        0x8889_0017 => Failure {
            kind: FailureKind::Unavailable,
            message: "Audio capture was interrupted because the system was too busy. Try recording again.".into(),
            fix: None,
        },
        // E_ACCESSDENIED
        0x8007_0005 => Failure {
            kind: FailureKind::PermissionDenied,
            message: "Minutae isn't allowed to access audio. Allow microphone access in Windows Privacy settings and try again.".into(),
            fix: Some("Open Windows Settings".into()),
        },
        // E_NOTFOUND / ERROR_NOT_FOUND
        0x8007_0490 => Failure {
            kind: FailureKind::Unavailable,
            message: "The selected audio device wasn't found. Reconnect it or choose another device in Settings.".into(),
            fix: None,
        },
        _ => Failure {
            kind: FailureKind::Unavailable,
            message: "Windows audio ran into an error. Check your audio device and try again.".into(),
            fix: None,
        },
    }
}

/// Inspects a raw diagnostic error string (e.g. from `cpal`, Core Audio, or WASAPI) for a
/// platform error code and translates it to a plain-language [`Failure`].
///
/// Returns `None` when `raw` does not appear to contain a platform error code.
pub fn failure_from_platform_text(raw: &str) -> Option<Failure> {
    if let Some(code) = extract_os_status(raw) {
        return Some(failure_for_os_status(code));
    }
    if let Some(hr) = extract_hresult(raw) {
        return Some(failure_for_hresult(hr));
    }
    let upper = raw.to_ascii_uppercase();
    if upper.contains("AUDCLNT_E_DEVICE_INVALIDATED") {
        return Some(failure_for_hresult(0x8889_0004));
    }
    if upper.contains("AUDCLNT_E_UNSUPPORTED_FORMAT") {
        return Some(failure_for_hresult(0x8889_0008));
    }
    if upper.contains("AUDCLNT_E_DEVICE_IN_USE") {
        return Some(failure_for_hresult(0x8889_000A));
    }
    if upper.contains("AUDCLNT_E_SERVICE_NOT_RUNNING") {
        return Some(failure_for_hresult(0x8889_0010));
    }
    if upper.contains("AUDCLNT_E_CPUUSAGE_EXCEEDED") {
        return Some(failure_for_hresult(0x8889_0017));
    }
    if upper.contains("E_ACCESSDENIED") {
        return Some(failure_for_hresult(0x8007_0005));
    }
    if let Some(hex) = extract_first_hex_u32(raw) {
        if KNOWN_HRESULTS.contains(&hex) || (hex & 0x8000_0000) != 0 {
            return Some(failure_for_hresult(hex));
        }
        if KNOWN_OS_STATUS_CODES.contains(&(hex as i32)) {
            return Some(failure_for_os_status(hex as i32));
        }
        return Some(Failure {
            kind: FailureKind::Unavailable,
            message: "A system audio error occurred. Check your device and settings, then try again.".into(),
            fix: None,
        });
    }
    if upper.contains("OSSTATUS") {
        return Some(failure_for_os_status(0));
    }
    if upper.contains("HRESULT") {
        return Some(failure_for_hresult(0));
    }
    None
}

/// Ensures a string shown to the user never leaks `OSStatus`, `HRESULT`, or bare `0x` codes.
pub fn sanitize_user_message(raw: &str, fallback: &str) -> String {
    if let Some(f) = failure_from_platform_text(raw) {
        return f.message;
    }
    if contains_raw_platform_code(raw) {
        return fallback.to_string();
    }
    raw.to_string()
}

/// Returns `true` if `msg` contains `"OSStatus"`, `"HRESULT"` (case-insensitive), or a bare
/// `0x`/`0X` hex code. Used by tests and runtime guards.
pub fn contains_raw_platform_code(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("osstatus") || lower.contains("hresult") {
        return true;
    }
    let bytes = msg.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i] == b'0'
            && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X')
            && bytes[i + 2].is_ascii_hexdigit()
        {
            return true;
        }
    }
    false
}

fn extract_os_status(raw: &str) -> Option<i32> {
    let lower = raw.to_ascii_lowercase();
    let idx = lower.find("osstatus")?;
    let rest = raw[idx + "osstatus".len()..].trim_start_matches([' ', ':', '=', '(']);
    if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        let digits: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        return u32::from_str_radix(&digits, 16).ok().map(|v| v as i32);
    }
    let mut chars = rest.chars().peekable();
    let mut num = String::new();
    if matches!(chars.peek(), Some('-' | '+')) {
        num.push(chars.next().unwrap());
    }
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            num.push(c);
            chars.next();
        } else {
            break;
        }
    }
    num.parse::<i32>().ok()
}

fn extract_hresult(raw: &str) -> Option<u32> {
    let lower = raw.to_ascii_lowercase();
    let idx = lower.find("hresult")?;
    let rest = raw[idx + "hresult".len()..].trim_start_matches([' ', ':', '=', '(']);
    if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        let digits: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        return u32::from_str_radix(&digits, 16).ok();
    }
    let mut chars = rest.chars().peekable();
    let mut num = String::new();
    if matches!(chars.peek(), Some('-' | '+')) {
        num.push(chars.next().unwrap());
    }
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            num.push(c);
            chars.next();
        } else {
            break;
        }
    }
    num.parse::<i32>().ok().map(|v| v as u32)
}

fn extract_first_hex_u32(raw: &str) -> Option<u32> {
    let bytes = raw.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i] == b'0'
            && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X')
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let digits: String = raw[i + 2..]
                .chars()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            if let Ok(v) = u32::from_str_radix(&digits, 16) {
                return Some(v);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_os_status_or_hresult_mapping_leaks_raw_codes() {
        for &code in KNOWN_OS_STATUS_CODES {
            let f = failure_for_os_status(code);
            assert!(!f.message.is_empty(), "empty message for OSStatus {code}");
            assert!(
                !contains_raw_platform_code(&f.message),
                "OSStatus {code} leaked raw code: {}",
                f.message
            );
        }
        for unknown in [0, 1, -1, 123456, -99999] {
            let f = failure_for_os_status(unknown);
            assert!(!f.message.is_empty());
            assert!(
                !contains_raw_platform_code(&f.message),
                "unknown OSStatus {unknown} leaked raw code: {}",
                f.message
            );
        }

        for &hr in KNOWN_HRESULTS {
            let f = failure_for_hresult(hr);
            assert!(!f.message.is_empty(), "empty message for HRESULT 0x{hr:08X}");
            assert!(
                !contains_raw_platform_code(&f.message),
                "HRESULT 0x{hr:08X} leaked raw code: {}",
                f.message
            );
        }
        for unknown in [0u32, 0x8000_4005, 0xDEAD_BEEF] {
            let f = failure_for_hresult(unknown);
            assert!(!f.message.is_empty());
            assert!(
                !contains_raw_platform_code(&f.message),
                "unknown HRESULT 0x{unknown:08X} leaked raw code: {}",
                f.message
            );
        }
    }

    #[test]
    fn translates_known_raw_platform_strings() {
        let cases = [
            (
                "AudioHardwareCreateProcessTap failed (OSStatus 2003329396)",
                FailureKind::Unavailable,
            ),
            (
                "AudioDeviceStart failed (OSStatus 560947818)",
                FailureKind::Unavailable,
            ),
            (
                "CoreAudio failed (OSStatus 561017449)",
                FailureKind::PermissionDenied,
            ),
            (
                "ScreenCaptureKit failed (OSStatus -3801)",
                FailureKind::PermissionDenied,
            ),
            (
                "WASAPI stream failed: HRESULT 0x88890004 (AUDCLNT_E_DEVICE_INVALIDATED)",
                FailureKind::Unavailable,
            ),
            (
                "IAudioClient::Initialize failed with 0x80070005",
                FailureKind::PermissionDenied,
            ),
            (
                "AUDCLNT_E_DEVICE_IN_USE",
                FailureKind::PermissionDenied,
            ),
            (
                "Unknown failure 0x12345678",
                FailureKind::Unavailable,
            ),
        ];
        for (raw, expected_kind) in cases {
            let f = failure_from_platform_text(raw)
                .unwrap_or_else(|| panic!("expected translation for: {raw}"));
            assert_eq!(f.kind, expected_kind, "raw: {raw}");
            assert!(
                !contains_raw_platform_code(&f.message),
                "leaked raw code for {raw}: {}",
                f.message
            );
        }
    }

    #[test]
    fn sanitize_passes_plain_text_and_strips_raw_codes() {
        assert_eq!(
            sanitize_user_message("No microphone was found.", "fallback"),
            "No microphone was found."
        );
        let cleaned = sanitize_user_message(
            "AudioHardwareCreateProcessTap failed (OSStatus 2003329396)",
            "fallback",
        );
        assert!(!contains_raw_platform_code(&cleaned));
        assert!(cleaned.contains("System Settings"));
    }
}
