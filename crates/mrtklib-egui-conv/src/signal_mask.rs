//! RINEX 4.02 Tables 10–16, restricted to codes known by MRTKLIB obscodes.
//! Rows change only with carrier frequency; stored exclusions use backend tokens.

use crate::settings::MRTKLIB_SYSTEMS;
use serde::{Deserialize, Deserializer, Serialize, de::Error};
use std::collections::BTreeSet;

pub(crate) struct Group {
    pub name: &'static str,
    pub system: &'static str,
    pub rows: &'static [&'static [&'static str]],
}
impl Group {
    pub fn token(&self, code: &str) -> String {
        // RINEX Galileo E5(a+b) I is 8I; MRTKLIB obscodes calls code 37 8L.
        // RTKCONV does the same. This mapping is provisional: MRTKLIB may
        // change its string later, so keep the translation in this one place.
        let code = if self.system == "E" && code == "8I" {
            "8L"
        } else {
            code
        };
        format!("{}L{code}", self.system)
    }
    fn tokens(&self) -> impl Iterator<Item = String> + '_ {
        self.rows
            .iter()
            .flat_map(|row| row.iter().map(|code| self.token(code)))
    }
}

// RTKCONV codeopt.dfm display order, with explicit MRTKLIB system letters.
// RINEX table order within each system; equal-frequency bands share a row.
// GPS 1R/2R are absent because MRTKLIB obscodes does not know them.
pub(crate) const GROUPS: [Group; 7] = [
    Group {
        name: "GPS",
        system: "G",
        rows: &[
            &["1C", "1S", "1L", "1X", "1P", "1W", "1Y", "1M", "1N"],
            &["2C", "2D", "2S", "2L", "2X", "2P", "2W", "2Y", "2M", "2N"],
            &["5I", "5Q", "5X"],
        ],
    },
    Group {
        name: "GLONASS",
        system: "R",
        rows: &[
            &["1C", "1P"],
            &["4A", "4B", "4X"],
            &["2C", "2P"],
            &["6A", "6B", "6X"],
            &["3I", "3Q", "3X"],
        ],
    },
    Group {
        name: "Galileo",
        system: "E",
        rows: &[
            &["1A", "1B", "1C", "1X", "1Z"],
            &["5I", "5Q", "5X"],
            &["7I", "7Q", "7X"],
            &["8I", "8Q", "8X"],
            &["6A", "6B", "6C", "6X", "6Z"],
        ],
    },
    Group {
        name: "QZSS",
        system: "J",
        rows: &[
            &["1C", "1E", "1S", "1L", "1X", "1Z"],
            &["2S", "2L", "2X"],
            &["5I", "5Q", "5X", "5D", "5P", "5Z"],
            &["6S", "6L", "6X", "6E", "6Z"],
        ],
    },
    Group {
        name: "BDS",
        system: "C",
        rows: &[
            &["2I", "2Q", "2X"],
            &["1D", "1P", "1X", "1S", "1L", "1Z"],
            &["5D", "5P", "5X"],
            &["7I", "7Q", "7X", "7D", "7P", "7Z"],
            &["8D", "8P", "8X"],
            &["6I", "6Q", "6X", "6D", "6P", "6Z"],
        ],
    },
    Group {
        name: "NavIC",
        system: "I",
        rows: &[
            &["1D", "1P", "1X"],
            &["5A", "5B", "5C", "5X"],
            &["9A", "9B", "9C", "9X"],
        ],
    },
    Group {
        name: "SBAS",
        system: "S",
        rows: &[&["1C"], &["5I", "5Q", "5X"]],
    },
];

// Frozen pre-RINEX-4.02 table: legacy booleans were indexed in this exact order.
// These are MRTKLIB strings (including 8L), not the current RINEX display labels.
const LEGACY_CODES: [(&str, &[&str]); 7] = [
    (
        "G",
        &[
            "1C", "1P", "1W", "1Y", "1M", "1N", "1S", "1L", "2C", "2D", "2S", "2L", "2X", "2P",
            "2W", "2Y", "2M", "2N", "5I", "5Q", "5X",
        ],
    ),
    (
        "R",
        &[
            "1C", "1P", "2C", "2P", "3I", "3Q", "3X", "4A", "4B", "4X", "6A", "6B", "6X",
        ],
    ),
    (
        "E",
        &[
            "1C", "1A", "1B", "1X", "1Z", "5I", "5Q", "5X", "7I", "7Q", "7X", "6A", "6B", "6C",
            "6X", "6Z", "8L", "8Q", "8X",
        ],
    ),
    (
        "J",
        &[
            "1C", "1S", "1L", "1Z", "1X", "2S", "2L", "2X", "5I", "5Q", "5X", "5D", "5P", "5Z",
            "6S", "6L", "6X", "6E", "6Z",
        ],
    ),
    ("S", &["1C", "5I", "5Q", "5X"]),
    (
        "C",
        &[
            "2I", "2Q", "2X", "6I", "6Q", "6X", "7I", "7Q", "7X", "1D", "1P", "1X", "1A", "1N",
            "5D", "5P", "5X", "7D", "7P", "7Z", "8D", "8P", "8X", "6A",
        ],
    ),
    ("I", &["5A", "5B", "5C", "5X", "9A", "9B", "9C", "9X"]),
];

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) struct SignalMask {
    unchecked: BTreeSet<String>,
}
impl<'de> Deserialize<'de> for SignalMask {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum StoredMask {
            Tokens { unchecked: BTreeSet<String> },
            Legacy([Vec<bool>; 7]),
        }
        let unchecked = match StoredMask::deserialize(deserializer)? {
            StoredMask::Tokens { unchecked } => unchecked,
            StoredMask::Legacy(values) => {
                let mut unchecked = BTreeSet::new();
                for (values, (system, codes)) in values.into_iter().zip(LEGACY_CODES) {
                    if values.len() != codes.len() {
                        return Err(D::Error::custom(
                            "invalid legacy Signal Mask checkbox count",
                        ));
                    }
                    for (checked, code) in values.into_iter().zip(codes) {
                        if !checked {
                            unchecked.insert(format!("{system}L{code}"));
                        }
                    }
                }
                unchecked
            }
        };
        let result = Self { unchecked };
        result.validate_tokens().map_err(D::Error::custom)?;
        Ok(result)
    }
}
impl SignalMask {
    pub fn checked(&self, group: &Group, code: &str) -> bool {
        !self.unchecked.contains(&group.token(code))
    }
    pub fn set_checked(&mut self, group: &Group, code: &str, checked: bool) {
        let token = group.token(code);
        if checked {
            self.unchecked.remove(&token);
        } else {
            self.unchecked.insert(token);
        }
    }
    pub fn set_all(&mut self, checked: bool) {
        self.unchecked = if checked {
            BTreeSet::new()
        } else {
            GROUPS.iter().flat_map(Group::tokens).collect()
        };
    }
    pub fn validate_tokens(&self) -> Result<(), String> {
        let known: BTreeSet<_> = GROUPS.iter().flat_map(Group::tokens).collect();
        let missing: Vec<_> = self.unchecked.difference(&known).cloned().collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "Cannot preserve Signal Mask exclusions no longer offered: {}",
                missing.join(",")
            ))
        }
    }
    pub fn exclude_list(&self) -> Result<Option<String>, String> {
        self.validate_tokens()?;
        // Changing the display order must not reorder the command's system tokens.
        let tokens: Vec<_> = MRTKLIB_SYSTEMS
            .into_iter()
            .flat_map(|system| {
                GROUPS
                    .iter()
                    .filter(move |group| group.system == system)
                    .flat_map(Group::tokens)
            })
            .collect();
        if tokens.iter().all(|token| self.unchecked.contains(token)) {
            return Err("Select at least one signal code in Signal Mask".into());
        }
        let excluded: Vec<_> = tokens
            .into_iter()
            .filter(|token| self.unchecked.contains(token))
            .collect();
        Ok((!excluded.is_empty()).then(|| excluded.join(",")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtkconv_group_order_and_rinex_402_frequency_rows() {
        // RTKCONV display order; code rows from RINEX 4.02 Tables 10–16,
        // intersected with MRTKLIB obscodes.
        let expected = [
            (
                "GPS",
                "G",
                vec![
                    "1C 1S 1L 1X 1P 1W 1Y 1M 1N",
                    "2C 2D 2S 2L 2X 2P 2W 2Y 2M 2N",
                    "5I 5Q 5X",
                ],
            ),
            (
                "GLONASS",
                "R",
                vec!["1C 1P", "4A 4B 4X", "2C 2P", "6A 6B 6X", "3I 3Q 3X"],
            ),
            (
                "Galileo",
                "E",
                vec![
                    "1A 1B 1C 1X 1Z",
                    "5I 5Q 5X",
                    "7I 7Q 7X",
                    "8I 8Q 8X",
                    "6A 6B 6C 6X 6Z",
                ],
            ),
            (
                "QZSS",
                "J",
                vec![
                    "1C 1E 1S 1L 1X 1Z",
                    "2S 2L 2X",
                    "5I 5Q 5X 5D 5P 5Z",
                    "6S 6L 6X 6E 6Z",
                ],
            ),
            (
                "BDS",
                "C",
                vec![
                    "2I 2Q 2X",
                    "1D 1P 1X 1S 1L 1Z",
                    "5D 5P 5X",
                    "7I 7Q 7X 7D 7P 7Z",
                    "8D 8P 8X",
                    "6I 6Q 6X 6D 6P 6Z",
                ],
            ),
            ("NavIC", "I", vec!["1D 1P 1X", "5A 5B 5C 5X", "9A 9B 9C 9X"]),
            ("SBAS", "S", vec!["1C", "5I 5Q 5X"]),
        ];
        for (group, (name, system, rows)) in GROUPS.iter().zip(expected) {
            assert_eq!((group.name, group.system), (name, system));
            assert_eq!(
                group
                    .rows
                    .iter()
                    .map(|row| row.join(" "))
                    .collect::<Vec<_>>(),
                rows
            );
        }
        let tokens: BTreeSet<_> = GROUPS.iter().flat_map(Group::tokens).collect();
        assert_eq!(tokens.len(), 116);
        assert!(tokens.contains("EL8L"));
        assert!(!tokens.contains("EL8I"));
        for omitted in ["GL1R", "GL2R", "CL1A", "CL1N", "CL6A"] {
            assert!(!tokens.contains(omitted));
        }
    }

    #[test]
    fn defaults_exclusions_and_empty_selection() {
        let mut mask = SignalMask::default();
        assert_eq!(mask.exclude_list().unwrap(), None);
        mask.set_checked(&GROUPS[0], "1C", false);
        mask.set_checked(&GROUPS[2], "8I", false);
        mask.set_checked(&GROUPS[5], "9X", false);
        assert_eq!(mask.exclude_list().unwrap().unwrap(), "GL1C,EL8L,IL9X");
        mask.set_all(false);
        assert!(mask.exclude_list().unwrap_err().contains("at least one"));
        mask.set_all(true);
        assert_eq!(mask, SignalMask::default());
    }

    #[test]
    fn token_settings_and_command_order_are_independent_of_display_order() {
        let json = serde_json::json!({"unchecked":["CL2I", "IL9X", "SL5X"]});
        let mask: SignalMask = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(mask.exclude_list().unwrap().unwrap(), "SL5X,CL2I,IL9X");
        assert_eq!(serde_json::to_value(mask).unwrap(), json);
    }

    #[test]
    fn legacy_indices_migrate_by_token_including_reordered_and_new_codes() {
        let mut values = LEGACY_CODES.map(|(_, codes)| vec![true; codes.len()]);
        values[0][1] = false; // old GPS 1P, now column 5
        values[2][16] = false; // old Galileo 8L, now labelled 8I
        values[5][3] = false; // old BDS 6I, moved to the last frequency
        let mask: SignalMask =
            serde_json::from_value(serde_json::to_value(values).unwrap()).unwrap();
        assert_eq!(mask.exclude_list().unwrap().unwrap(), "GL1P,EL8L,CL6I");
        assert!(mask.checked(&GROUPS[0], "1X"));
        assert!(mask.checked(&GROUPS[3], "1E"));
        assert!(mask.checked(&GROUPS[4], "1S"));
        assert!(mask.checked(&GROUPS[5], "1D"));
        let saved = serde_json::to_value(&mask).unwrap();
        assert_eq!(
            saved,
            serde_json::json!({"unchecked":["CL6I", "EL8L", "GL1P"]})
        );
        assert_eq!(serde_json::from_value::<SignalMask>(saved).unwrap(), mask);
    }

    #[test]
    fn removed_default_codes_are_dropped_but_exclusions_and_unknown_tokens_fail() {
        let values = LEGACY_CODES.map(|(_, codes)| vec![true; codes.len()]);
        assert_eq!(
            serde_json::from_value::<SignalMask>(serde_json::to_value(&values).unwrap()).unwrap(),
            SignalMask::default()
        );
        for (index, token) in [(12, "CL1A"), (13, "CL1N"), (23, "CL6A")] {
            let mut old = values.clone();
            old[5][index] = false;
            let error = serde_json::from_value::<SignalMask>(serde_json::to_value(old).unwrap())
                .unwrap_err()
                .to_string();
            assert!(error.contains(token), "{error}");
        }
        for json in [
            r#"{"unchecked":["GL1R"]}"#,
            r#"{"unchecked":["EL8I"]}"#,
            "[[],[],[],[],[],[],[]]",
        ] {
            assert!(serde_json::from_str::<SignalMask>(json).is_err());
        }
    }
}
