//! TinyASR's language packs (C249), pinned: small speech models of 30 to 40 MB, each for a few languages, which QuickAI
//! runs itself (`tiny`). They are `TelegramMessenger/TinyASR` on Hugging Face at one commit (2027-01-01, version 10),
//! trained on YODAS (CC BY 3.0). A pack is used for the languages named here; some also know one that another pack knows.

use super::settings::{SpeechEngine, SpeechFile, SpeechModel, SpeechSource};

/// What finds the speech in a recording for every pack: Silero's voice detector, kept once beside them.
pub const DETECTOR: SpeechFile = SpeechFile {
    name: "silero_vad.onnx.gz",
    bytes: 1_936_861,
    sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
};

/// A pack: its file, and what it is for. All have the id of the one choice they are in the Settings (`settings::TINY`).
macro_rules! pack {
    ($name:literal, $bytes:literal, $sha256:literal, $languages:literal) => {
        SpeechModel {
            id: super::settings::TINY,
            name: "TinyASR",
            engine: SpeechEngine::Tiny,
            source: SpeechSource::HuggingFace {
                repo: "TelegramMessenger/TinyASR",
                commit: "688bb321efd4609a4ff1378647faba0a6ce4e48e",
                inside: "models/",
            },
            folder: "tinyasr",
            files: &[
                SpeechFile {
                    name: concat!($name, ".tzf.gz"),
                    bytes: $bytes,
                    sha256: $sha256,
                },
                DETECTOR,
            ],
            about: $languages,
        }
    };
}

/// The packs, each with the languages it is used for.
pub const PACKS: [SpeechModel; 37] = [
    pack!(
        "en-ru-uk",
        33_400_935,
        "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
        "English, Russian and Ukrainian"
    ),
    pack!(
        "en-es-it-pt",
        32_201_841,
        "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20",
        "Spanish, Italian and Portuguese"
    ),
    pack!(
        "fr-de",
        32_274_593,
        "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226",
        "French and German"
    ),
    pack!(
        "pl-cs-sk",
        31_813_763,
        "66ecf9a7b787e9dc77e8b1eb56357e38f309101ea8c531825b34961f8da891fd",
        "Polish, Czech and Slovak"
    ),
    pack!(
        "nl-sv-no-da-is-af",
        38_278_216,
        "f3953e13b986071c11fc333ae6d9ca973fc0a67e9364fb5203e4ac7082e8d234",
        "Dutch, Swedish, Norwegian, Norwegian Nynorsk, Danish, Icelandic and Afrikaans"
    ),
    pack!(
        "ro-sq",
        36_809_390,
        "3ded1e7a2330cf38ebabbf1521d90f91ab6f3c32fbf01be009910fc190546d91",
        "Romanian and Albanian"
    ),
    pack!(
        "hu-fi-et",
        37_774_766,
        "1a9748a89206e1dd0d34111d36e9c26e6ce81118da9258287601adcaaebca353",
        "Hungarian, Finnish and Estonian"
    ),
    pack!(
        "el",
        35_845_004,
        "d3f8672c1908d2bcc34c92ee33b32ea89deea0c0e94559b923d5b4a7f3cc2361",
        "Greek"
    ),
    pack!(
        "bg-sr-hr-bs-sl-mk",
        36_792_910,
        "5a0818f88129b4ca15a6e5684901329a056661d9b8b8025d69ac8bb242d9d189",
        "Bulgarian, Serbian, Croatian, Bosnian, Slovenian and Macedonian"
    ),
    pack!(
        "be",
        36_771_925,
        "550c75a2e67f7d9a8f9a294a30d174ea3d4e6823035ce7905581f034c406f744",
        "Belarusian"
    ),
    pack!(
        "lt-lv",
        36_807_639,
        "908d833e27a77289c20ff114b9567e45836d33eb7b79af037df649906b7d6991",
        "Lithuanian and Latvian"
    ),
    pack!(
        "hi-mr-ur",
        31_845_582,
        "e3e961db0dfb0fc7508b70015280a1e7aae97d5a458840ca08b7d475e59a94ed",
        "Hindi, Marathi and Urdu"
    ),
    pack!(
        "bn",
        35_834_382,
        "acf676cdf33b97072f83224a5af7af105f1a4d86d7e448b6a4afc5d387cba791",
        "Bengali"
    ),
    pack!(
        "gu-bn-pa-si-or-as",
        38_290_793,
        "5199fb8981ed019731d7baa1b078043607814b9c10ee76f0ef741a4583d9c83d",
        "Gujarati, Punjabi, Sinhala, Odia and Assamese"
    ),
    pack!(
        "ta-te-kn-ml",
        38_749_394,
        "650a602c38c3472f0edc7aed79419fa059dc1b8887dc2e49e2333503add04853",
        "Tamil, Telugu, Kannada and Malayalam"
    ),
    pack!(
        "zh",
        37_248_428,
        "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59",
        "Chinese"
    ),
    pack!(
        "yue",
        39_728_127,
        "8e7cce5aed5c546930259bb7f0eb5073b72194c2a403775b5b30e00c32fec29e",
        "Cantonese"
    ),
    pack!(
        "ja",
        38_764_152,
        "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7",
        "Japanese"
    ),
    pack!(
        "ko",
        37_771_646,
        "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0",
        "Korean"
    ),
    pack!(
        "ar",
        31_288_180,
        "ab77dcb6a17fd2b4b0d0ecf1534f6b1147ab28dbabcd6e5a4c4340bdd5eeb4e3",
        "Arabic"
    ),
    pack!(
        "fa",
        35_815_690,
        "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f",
        "Persian"
    ),
    pack!(
        "am",
        36_730_123,
        "51a75b6df8bdc1b1d220015c5a9849499dfe63b8e1c59b7e9d4fa5777f6bb827",
        "Amharic"
    ),
    pack!(
        "ku",
        36_787_158,
        "142e1985f19571e75761fecd7d40d27d67f6c21090e4245cdebbb28205b08ae8",
        "Kurdish (Kurmanji) and Kurdish (Sorani)"
    ),
    pack!(
        "he",
        37_799_563,
        "dcda824d137c690816796803af6dfccaab82beb3a1d9387e446803b12aa2d365",
        "Hebrew"
    ),
    pack!(
        "id-ms",
        31_307_736,
        "5f4dc3a9a59b4ffbac3dfcef3cbd487c1859cb3967f38c1400e7a85230ae7eac",
        "Indonesian and Malay"
    ),
    pack!(
        "vi",
        36_794_068,
        "57435cb0ccc03aabd571b15fe550dcb5474f7abc75d4e7f541aaa7d5cf6d25fe",
        "Vietnamese"
    ),
    pack!(
        "th-lo",
        36_804_870,
        "0293cfe94a3a344c308365e348570427d6436f7bcc737da961d69eedc4c2b7d8",
        "Thai and Lao"
    ),
    pack!(
        "my",
        35_838_550,
        "d0deec7b8c745e5f66424c3b98e745d300b0c5f881372a040216dfcbdffda7ce",
        "Burmese"
    ),
    pack!(
        "en-km",
        30_127_841,
        "3c967ecf85208ef859f8610084df306b844f01a82f072aeda1413f960774d590",
        "Khmer"
    ),
    pack!(
        "tr-az",
        31_313_496,
        "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78",
        "Turkish and Azerbaijani"
    ),
    pack!(
        "uz",
        34_192_838,
        "28593eb4d94907077162a508c3953913e25ee1ae7e1c49888812e86e4a955546",
        "Uzbek"
    ),
    pack!(
        "kk-ky",
        37_766_858,
        "9af0bc3bb49824d7c5e02a9f81118b19d5d8984af75479a8ab18e8e0ccc7bd12",
        "Kazakh and Kyrgyz"
    ),
    pack!(
        "tg",
        36_742_394,
        "362f72d70df36b7c7dfeb78b440165d2c3035468dcb39eed0997aa371ebe2f69",
        "Tajik"
    ),
    pack!(
        "tk",
        36_778_359,
        "17c8a03f92f6a80f3d20536fea81b685b8fe801f7b2226c767cf0f27fb27c967",
        "Turkmen"
    ),
    pack!(
        "mn",
        36_715_471,
        "4ad0c074a4996f2e7de27a96504b5967fb53dc218b1c701c7c7b34d87f50f295",
        "Mongolian"
    ),
    pack!(
        "tt-ba",
        37_754_681,
        "3417ec872ce7cd9fff0935534a01d788d05b66d5c3e1b6c84f2b46d020442052",
        "Tatar and Bashkir"
    ),
    pack!(
        "ka-hy",
        36_813_389,
        "28977ea8f4dae34968e1bc8f717dc8c34773fdbad97e5991c4fa369e22e5d73b",
        "Georgian and Armenian"
    ),
];

/// The languages TinyASR is used for: whisper's code, the pack, and the pack's own code. `nb` is what a system calls the
/// Norwegian whisper calls `no`.
const LANGUAGES: [(&str, &str, &str); 76] = [
    ("en", "en-ru-uk", "en"),
    ("ru", "en-ru-uk", "ru"),
    ("uk", "en-ru-uk", "uk"),
    ("es", "en-es-it-pt", "es"),
    ("it", "en-es-it-pt", "it"),
    ("pt", "en-es-it-pt", "pt"),
    ("fr", "fr-de", "fr"),
    ("de", "fr-de", "de"),
    ("pl", "pl-cs-sk", "pl"),
    ("cs", "pl-cs-sk", "cs"),
    ("sk", "pl-cs-sk", "sk"),
    ("nl", "nl-sv-no-da-is-af", "nl"),
    ("sv", "nl-sv-no-da-is-af", "sv"),
    ("no", "nl-sv-no-da-is-af", "no-Bokmål"),
    ("nb", "nl-sv-no-da-is-af", "no-Bokmål"),
    ("nn", "nl-sv-no-da-is-af", "no-Nynorsk"),
    ("da", "nl-sv-no-da-is-af", "da"),
    ("is", "nl-sv-no-da-is-af", "is"),
    ("af", "nl-sv-no-da-is-af", "af"),
    ("ro", "ro-sq", "ro"),
    ("sq", "ro-sq", "sq"),
    ("hu", "hu-fi-et", "hu"),
    ("fi", "hu-fi-et", "fi"),
    ("et", "hu-fi-et", "et"),
    ("el", "el", "el"),
    ("bg", "bg-sr-hr-bs-sl-mk", "bg"),
    ("sr", "bg-sr-hr-bs-sl-mk", "sr"),
    ("hr", "bg-sr-hr-bs-sl-mk", "hr"),
    ("bs", "bg-sr-hr-bs-sl-mk", "bs"),
    ("sl", "bg-sr-hr-bs-sl-mk", "sl"),
    ("mk", "bg-sr-hr-bs-sl-mk", "mk"),
    ("be", "be", "be"),
    ("lt", "lt-lv", "lt"),
    ("lv", "lt-lv", "lv"),
    ("hi", "hi-mr-ur", "hi"),
    ("mr", "hi-mr-ur", "mr"),
    ("ur", "hi-mr-ur", "ur"),
    ("bn", "bn", "bn"),
    ("gu", "gu-bn-pa-si-or-as", "gu"),
    ("pa", "gu-bn-pa-si-or-as", "pa"),
    ("si", "gu-bn-pa-si-or-as", "si"),
    ("or", "gu-bn-pa-si-or-as", "or"),
    ("as", "gu-bn-pa-si-or-as", "as"),
    ("ta", "ta-te-kn-ml", "ta"),
    ("te", "ta-te-kn-ml", "te"),
    ("kn", "ta-te-kn-ml", "kn"),
    ("ml", "ta-te-kn-ml", "ml"),
    ("zh", "zh", "zh-Hans"),
    ("yue", "yue", "yue"),
    ("ja", "ja", "ja"),
    ("ko", "ko", "ko"),
    ("ar", "ar", "ar"),
    ("fa", "fa", "fa"),
    ("am", "am", "am"),
    ("ku", "ku", "ku-Kurmanji"),
    ("ckb", "ku", "ku-Sorani"),
    ("he", "he", "he"),
    ("id", "id-ms", "id"),
    ("ms", "id-ms", "ms"),
    ("vi", "vi", "vi"),
    ("th", "th-lo", "th"),
    ("lo", "th-lo", "lo"),
    ("my", "my", "my"),
    ("km", "en-km", "km"),
    ("tr", "tr-az", "tr"),
    ("az", "tr-az", "az"),
    ("uz", "uz", "uz-Latn"),
    ("kk", "kk-ky", "kk"),
    ("ky", "kk-ky", "ky"),
    ("tg", "tg", "tg"),
    ("tk", "tk", "tk"),
    ("mn", "mn", "mn"),
    ("tt", "tt-ba", "tt"),
    ("ba", "tt-ba", "ba"),
    ("ka", "ka-hy", "ka"),
    ("hy", "ka-hy", "hy"),
];

/// The pack that hears `language` (whisper's code), and what it calls it; `None` for a language TinyASR is not used for.
/// Chinese is written in the traditional characters where the system writes them.
pub fn pack_for(language: &str) -> Option<(&'static SpeechModel, &'static str)> {
    let (_, name, code) = LANGUAGES.iter().find(|(l, _, _)| *l == language)?;
    let pack = PACKS.iter().find(|p| {
        p.files[0]
            .name
            .strip_suffix(".tzf.gz")
            .is_some_and(|n| n == *name)
    })?;
    let code = if *code == "zh-Hans" && super::languages::system_writes_traditional() {
        "zh-Hant"
    } else {
        *code
    };
    Some((pack, code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::languages;

    /// Every language has its pack, every pack a language, and each says which languages it is for.
    #[test]
    fn p3_i112_every_language_of_tinyasr_has_its_pack() {
        for (i, (code, name, _)) in LANGUAGES.iter().enumerate() {
            let (pack, _) = pack_for(code).unwrap_or_else(|| panic!("{code}: no pack {name}"));
            assert!(
                !LANGUAGES[..i].iter().any(|(c, _, _)| c == code),
                "{code} twice"
            );
            if *code != "nb" {
                let language = languages::language(code).unwrap_or_else(|| panic!("{code}"));
                assert!(
                    pack.about.contains(language.name),
                    "{}: {}",
                    language.name,
                    pack.about
                );
            }
        }
        for (i, pack) in PACKS.iter().enumerate() {
            let file = pack.files[0];
            assert!(LANGUAGES
                .iter()
                .any(|(_, n, _)| file.name == format!("{n}.tzf.gz")));
            assert!(!PACKS[..i].iter().any(|p| p.files[0] == file));
            assert_eq!(file.sha256.len(), 64, "{}", file.name);
            assert!(
                (30_000_000..40_000_000).contains(&file.bytes),
                "{}",
                file.name
            );
            assert_eq!(
                (pack.files.len(), pack.files[1], pack.folder),
                (2, DETECTOR, "tinyasr")
            );
        }
        // what Parakeet knows, TinyASR knows too, but Maltese
        for code in languages::PARAKEET {
            assert_eq!(pack_for(code).is_some(), code != "mt", "{code}");
        }
        for code in ["zu", "ne", "sa", "sd", ""] {
            assert!(pack_for(code).is_none(), "{code}");
        }
    }
}
