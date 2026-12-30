//! Pure diagnostic text boundary and one-operation state. No OS calls.
pub const BOUNDARY_NOTICE: &str =
    "Synthetic JSON only. Native line breaks use LF; mixed endings and NUL are unqualified.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Editors {
    pub input: String,
    pub output: String,
}

// Windows Rich Edit raw paragraphs are exposed as CR or CRLF. For this
// bounded diagnostic, the model explicitly uses LF. This is NOT a claim of
// arbitrary-input newline parity with the existing production editor.
pub fn decode_native(units: &[u16]) -> Result<String, &'static str> {
    if units.contains(&0) {
        return Err("NUL in native text is not supported by this diagnostic.");
    }
    let text = String::from_utf16(units).map_err(|_| "Invalid UTF-16 in native text.")?;
    if text.contains('\u{fffc}') {
        return Err("Embedded object text is not supported by this diagnostic.");
    }
    if text.contains('\r') {
        Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Ok(text)
    }
}

// Only canonical LF text may cross back into the native control. Reject
// unsupported input rather than silently truncate, replace or normalize it.
pub fn validate_model(text: &str) -> Result<(), &'static str> {
    if text.contains('\0') {
        return Err("NUL is not supported by this diagnostic.");
    }
    if text.contains('\r') {
        return Err("Non-LF line endings are not supported by this diagnostic.");
    }
    if text.contains('\u{fffc}') {
        return Err("Embedded object text is not supported by this diagnostic.");
    }
    Ok(())
}
pub fn encode_native(text: &str) -> Result<Vec<u16>, &'static str> {
    validate_model(text)?;
    let count = text.encode_utf16().count();
    let capacity = count.checked_add(1).ok_or("Text is too large.")?;
    let mut out = Vec::new();
    out.try_reserve_exact(capacity)
        .map_err(|_| "Not enough memory for text.")?;
    out.extend(text.encode_utf16());
    out.push(0);
    Ok(out)
}

/// Classify only the diagnostic's exact ordinary key chords.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Input,
    Output,
    Run,
    ConsumeRepeat,
}

pub fn shortcut(
    key: u32,
    system: bool,
    alt_context: bool,
    ctrl: bool,
    shift: bool,
    repeated: bool,
) -> Option<Shortcut> {
    if shift {
        return None;
    }
    let action = match (key, system, alt_context, ctrl) {
        (0x49, true, true, false) => Shortcut::Input,
        (0x4f, true, true, false) => Shortcut::Output,
        (0x0d, false, false, true) => Shortcut::Run,
        _ => return None,
    };
    Some(if repeated { Shortcut::ConsumeRepeat } else { action })
}

#[derive(Debug, Default)]
pub struct Operations {
    undo: Vec<Editors>,
    redo: Vec<Editors>,
}

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Run,
    OutputToInput,
    Clear,
    Undo,
    Redo,
}

impl Operations {
    fn snapshot(&mut self, current: &Editors) {
        self.undo.push(current.clone());
        if self.undo.len() > 50 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    // Same registry dispatch and exact input bytes. The window layer stops
    // further operations if the native readback cannot restore the model.
    pub fn apply(
        &mut self,
        action: Action,
        current: &Editors,
    ) -> Result<(Editors, String), String> {
        validate_model(&current.input).map_err(str::to_owned)?;
        validate_model(&current.output).map_err(str::to_owned)?;
        let mut next = current.clone();
        let status = match action {
            Action::Run => {
                self.snapshot(current);
                match devtexttools::run_op("dev-json-pretty", &current.input, "") {
                    Ok(output) => {
                        validate_model(&output).map_err(str::to_owned)?;
                        next.output = output;
                        "JSON Format / Beautify done".to_owned()
                    }
                    Err(error) => return Ok((next, error)),
                }
            }
            Action::OutputToInput => {
                self.snapshot(current);
                next.input = current.output.clone();
                next.output.clear();
                "Output copied to input".to_owned()
            }
            Action::Clear => {
                self.snapshot(current);
                next = Editors::default();
                "Cleared both editors".to_owned()
            }
            Action::Undo => {
                if let Some(previous) = self.undo.pop() {
                    self.redo.push(current.clone());
                    next = previous;
                    "Undid the last action".to_owned()
                } else {
                    "Nothing to undo".to_owned()
                }
            }
            Action::Redo => {
                if let Some(following) = self.redo.pop() {
                    self.undo.push(current.clone());
                    next = following;
                    "Redid the last action".to_owned()
                } else {
                    "Nothing to redo".to_owned()
                }
            }
        };
        validate_model(&next.input).map_err(str::to_owned)?;
        validate_model(&next.output).map_err(str::to_owned)?;
        Ok((next, status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_routes_exact_chords_and_consumes_repeats() {
        use Shortcut::*;
        assert_eq!(shortcut(0x49, true, true, false, false, false), Some(Input));
        assert_eq!(shortcut(0x4f, true, true, false, false, false), Some(Output));
        assert_eq!(shortcut(0x0d, false, false, true, false, false), Some(Run));
        assert_eq!(shortcut(0x0d, false, false, true, false, true), Some(ConsumeRepeat));
        assert_eq!(shortcut(0x49, true, true, false, false, true), Some(ConsumeRepeat));
        assert_eq!(shortcut(0x49, true, true, true, false, false), None);
        assert_eq!(shortcut(0x49, true, true, false, true, false), None);
        assert_eq!(shortcut(0x09, true, true, false, false, false), None);
        assert_eq!(shortcut(0x73, true, true, false, false, false), None);
        assert_eq!(shortcut(0x0d, false, false, false, false, false), None);
        assert_eq!(shortcut(0x0d, true, true, true, false, false), None);
    }

    #[test]
    fn explicit_copy_model_retains_exact_lf_unicode_and_refuses_invalid() {
        let model = "a\n\u{1f680}e\u{301}\n\n";
        assert_eq!(validate_model(model), Ok(()));
        let units = encode_native(model).unwrap();
        assert_eq!(String::from_utf16(&units[..units.len()-1]).unwrap(), model);
        assert!(validate_model("a\0b").is_err());
        assert!(validate_model("a\r\nb").is_err());
        assert!(validate_model("\u{fffc}").is_err());
    }

    #[test]
    fn valid_unicode_and_canonical_lf_round_trip() {
        let text = "Latin e\u{301} 日本語 العربية हिन्दी 😀\nend\n";
        let encoded = encode_native(text).expect("synthetic fixture");
        assert_eq!(encoded.last(), Some(&0));
        assert_eq!(
            decode_native(&encoded[..encoded.len() - 1]).as_deref(),
            Ok(text)
        );
        let native = "a\rb\r\nc\n".encode_utf16().collect::<Vec<_>>();
        assert_eq!(decode_native(&native).as_deref(), Ok("a\nb\nc\n"));
    }

    #[test]
    fn refuses_unsupported_inputs_instead_of_truncation() {
        assert!(decode_native(&[65, 0, 66]).is_err());
        assert!(decode_native(&[0xd800]).is_err());
        assert!(decode_native(&[0xfffc]).is_err());
        assert!(encode_native("a\0b").is_err());
        assert!(encode_native("a\rb").is_err());
        assert!(encode_native("a\r\nb").is_err());
        assert!(encode_native("\u{fffc}").is_err());
    }

    #[test]
    fn large_synthetic_text_not_capped_at_legacy_edit_limit() {
        let text = "😀x\n".repeat(40_000);
        let encoded = encode_native(&text).expect("synthetic fixture");
        assert!(encoded.len() > 65_536);
        assert_eq!(
            decode_native(&encoded[..encoded.len() - 1]).as_deref(),
            Ok(text.as_str())
        );
    }

    #[test]
    fn real_operation_editable_output_copy_clear_and_undo() {
        let mut history = Operations::default();
        let start = Editors {
            input: "{\"name\":\"日本語😀\",\"n\":1}".into(),
            output: "edited output".into(),
        };
        let (pretty, _) = history.apply(Action::Run, &start).expect("operation");
        assert_eq!(
            pretty.output,
            devtexttools::run_op("dev-json-pretty", &start.input, "").expect("registry")
        );
        assert_eq!(pretty.input, start.input);
        let (undo, _) = history.apply(Action::Undo, &pretty).expect("undo");
        assert_eq!(undo, start);
        let (redo, _) = history.apply(Action::Redo, &undo).expect("redo");
        assert_eq!(redo, pretty);
        let (copied, _) = history.apply(Action::OutputToInput, &redo).expect("copy");
        assert_eq!(copied.input, redo.output);
        assert!(copied.output.is_empty());
        let (cleared, _) = history.apply(Action::Clear, &copied).expect("clear");
        assert_eq!(cleared, Editors::default());
    }

    #[test]
    fn invalid_json_retains_previous_editable_output() {
        let mut history = Operations::default();
        let state = Editors {
            input: "{".into(),
            output: "previous".into(),
        };
        let (next, status) = history.apply(Action::Run, &state).expect("visible error");
        assert_eq!(next, state);
        assert!(status.contains("Invalid JSON"));
    }
}
