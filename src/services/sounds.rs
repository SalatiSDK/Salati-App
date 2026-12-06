//! Owner-chosen adhan recordings, embedded in the executable.
//!
//! Independent of UI and platform APIs: the platform layer only decodes the
//! bytes returned by [`SoundChoice::bytes`]. Nothing is read from disk, so a
//! moved or partial install can never lose a recording.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SoundChoice {
    AbdulrahmanAlhindi,
    AhmedAlnafis,
    MansorAlzhrani,
    /// Default recording. Saved settings from before 1.18 that chose the
    /// removed synthesized cue ("tone") load as this recording.
    #[default]
    #[serde(alias = "tone")]
    MesharyAlafase,
    NasserAlqatami,
    YaserFaylakawi,
}
impl SoundChoice {
    pub const ALL: [Self; 6] = [
        Self::AbdulrahmanAlhindi,
        Self::AhmedAlnafis,
        Self::MansorAlzhrani,
        Self::MesharyAlafase,
        Self::NasserAlqatami,
        Self::YaserFaylakawi,
    ];
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|value| *value == self)
            .expect("Complete catalog")
    }
    /// Stable file name of the recording in assets/adhan.
    pub fn file(self) -> &'static str {
        match self {
            Self::AbdulrahmanAlhindi => "abdulrahman-alhindi.mp3",
            Self::AhmedAlnafis => "ahmed-alnafis.mp3",
            Self::MansorAlzhrani => "mansor-alzhrani.mp3",
            Self::MesharyAlafase => "meshary-alafase.mp3",
            Self::NasserAlqatami => "nasser-alqatami.mp3",
            Self::YaserFaylakawi => "yaser-faylakawi.mp3",
        }
    }
    /// The embedded MP3 bytes.
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::AbdulrahmanAlhindi => {
                include_bytes!("../../assets/adhan/abdulrahman-alhindi.mp3")
            }
            Self::AhmedAlnafis => include_bytes!("../../assets/adhan/ahmed-alnafis.mp3"),
            Self::MansorAlzhrani => include_bytes!("../../assets/adhan/mansor-alzhrani.mp3"),
            Self::MesharyAlafase => include_bytes!("../../assets/adhan/meshary-alafase.mp3"),
            Self::NasserAlqatami => include_bytes!("../../assets/adhan/nasser-alqatami.mp3"),
            Self::YaserFaylakawi => include_bytes!("../../assets/adhan/yaser-faylakawi.mp3"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SoundChoice;
    fn looks_like_mp3(bytes: &[u8]) -> bool {
        bytes.starts_with(b"ID3")
            || (bytes.len() > 1 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0)
    }
    #[test]
    fn every_recording_is_embedded_and_plausible() {
        for sound in SoundChoice::ALL {
            let bytes = sound.bytes();
            assert!(bytes.len() > 64 * 1024, "{sound:?} too small");
            assert!(bytes.len() < 10 * 1024 * 1024, "{sound:?} too large");
            assert!(looks_like_mp3(bytes), "{sound:?} is not MP3");
            assert_eq!(SoundChoice::ALL[sound.index()], sound);
        }
    }
    #[test]
    fn removed_tone_migrates_to_default_recording() {
        let old: [SoundChoice; 2] =
            serde_json::from_str(r#"["tone","abdulrahman-alhindi"]"#).unwrap();
        assert_eq!(
            old,
            [SoundChoice::MesharyAlafase, SoundChoice::AbdulrahmanAlhindi]
        );
        assert_eq!(SoundChoice::default(), SoundChoice::MesharyAlafase);
        assert_eq!(
            serde_json::to_string(&SoundChoice::MesharyAlafase).unwrap(),
            "\"meshary-alafase\""
        );
        assert!(serde_json::from_str::<SoundChoice>("\"../escape.mp3\"").is_err());
    }
}
