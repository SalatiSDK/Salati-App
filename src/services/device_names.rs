//! Readable names for audio outputs. The system builds them as
//! "Kind (Device)", so several outputs of one device differ only at the end,
//! exactly where a narrow row cuts them. Show the part that differs first.

/// A main line and a smaller second line (empty when the name has one part).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub title: String,
    pub detail: String,
}

fn parts(name: &str) -> Option<(&str, &str)> {
    let (kind, rest) = name.trim().split_once(" (")?;
    let device = rest.strip_suffix(')')?.trim();
    let kind = kind.trim();
    (!kind.is_empty() && !device.is_empty()).then_some((kind, device))
}

/// Labels in the same order as `names`. No text is dropped: whatever is not in
/// the title is in the detail.
pub fn labels(names: &[String]) -> Vec<Label> {
    let split: Vec<_> = names.iter().map(|name| parts(name)).collect();
    names
        .iter()
        .zip(&split)
        .map(|(name, own)| {
            let whole = Label {
                title: name.trim().into(),
                detail: String::new(),
            };
            let Some((kind, device)) = *own else {
                return whole;
            };
            let devices = split.iter().flatten().filter(|o| o.1 == device).count();
            let kinds = split.iter().flatten().filter(|o| o.0 == kind).count();
            let (title, detail) = if devices == 1 {
                (device, kind)
            } else if kinds == 1 {
                // One sound card with several sockets or screens: the kind differs.
                (kind, device)
            } else {
                return whole;
            };
            Label {
                title: title.into(),
                detail: detail.into(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn of(names: &[&str]) -> Vec<(String, String)> {
        labels(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>())
            .into_iter()
            .map(|l| (l.title, l.detail))
            .collect()
    }
    fn pair(title: &str, detail: &str) -> (String, String) {
        (title.into(), detail.into())
    }
    #[test]
    fn outputs_of_one_mixer_lead_with_the_part_that_differs() {
        assert_eq!(
            of(&[
                "Speakers (Studio Mixer Chat)",
                "Speakers (Studio Mixer Main Stereo)",
            ]),
            [
                pair("Studio Mixer Chat", "Speakers"),
                pair("Studio Mixer Main Stereo", "Speakers"),
            ]
        );
    }
    #[test]
    fn one_card_with_several_outputs_leads_with_the_output() {
        assert_eq!(
            of(&[
                "Screen A (Graphics Audio)",
                "Screen B (Graphics Audio)",
                "مكبرات الصوت (USB Audio (2))",
            ]),
            [
                pair("Screen A", "Graphics Audio"),
                pair("Screen B", "Graphics Audio"),
                pair("USB Audio (2)", "مكبرات الصوت"),
            ]
        );
    }
    #[test]
    fn unusual_names_are_kept_whole() {
        for name in ["Headset", "Speakers (", "(Device)", "Speakers ()", ""] {
            assert_eq!(of(&[name]), [pair(name, "")]);
        }
        // Nothing distinguishes these two, so neither part may be hidden.
        assert_eq!(
            of(&["A (B)", "A (B)"]),
            [pair("A (B)", ""), pair("A (B)", "")]
        );
    }
}
