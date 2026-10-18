//! Provider definitions shared by settings, the map and both configuration dialogs.
use serde::{Deserialize, Serialize};

pub(crate) const GSI_TERMS: &str = "https://maps.gsi.go.jp/development/ichiran.html";
pub(crate) const OSM_TERMS: &str = "https://operations.osmfoundation.org/policies/tiles/";
pub(crate) const OSM_COPYRIGHT: &str = "https://www.openstreetmap.org/copyright";
pub(crate) const CACHE_REASON: &str = "OpenStreetMap requires the disk cache";
pub(crate) const MAP_NOTES: &str = "Map tiles are fetched from the network and cached on disk under each provider's terms. Only visible tiles are requested; no bulk download.";

// GSI's required source credits are data, selected by the rendered tile zoom.
const SHORELINE: &str = "Shoreline data is derived from: United States. National Imagery and Mapping Agency. \"Vector Map Level 0 (VMAP0).\" Bethesda, MD: Denver, CO: The Agency; USGS Information Services, 1997.";
const BATHYMETRY: &str = "The bathymetric contours are derived from those contained within the GEBCO Digital Atlas, published by the BODC on behalf of IOC and IHO (2003) (https://www.gebco.net)";
const COAST_GUARD: &str = "海上保安庁許可第292502号（水路業務法第25条に基づく類似刊行物）";

pub(crate) struct Attribution {
    pub base: &'static str,
    pub extras: &'static [(std::ops::RangeInclusive<u8>, &'static str)],
}
impl Attribution {
    pub fn at_zoom(&self, zoom: u8) -> String {
        std::iter::once(self.base)
            .chain(
                self.extras
                    .iter()
                    .filter(|(range, _)| range.contains(&zoom))
                    .map(|(_, credit)| *credit),
            )
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Preset {
    GsiPale,
    GsiStandard,
    GsiPhoto,
    #[default]
    OpenStreetMap,
    Custom,
}
impl Preset {
    pub const ALL: [Self; 5] = [
        Self::GsiPale,
        Self::GsiStandard,
        Self::GsiPhoto,
        Self::OpenStreetMap,
        Self::Custom,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::GsiPale => "GSI pale",
            Self::GsiStandard => "GSI standard",
            Self::GsiPhoto => "GSI photo",
            Self::OpenStreetMap => "OpenStreetMap",
            Self::Custom => "Custom",
        }
    }
    pub fn url(self) -> &'static str {
        match self {
            Self::GsiPale => "https://cyberjapandata.gsi.go.jp/xyz/pale/{z}/{x}/{y}.png",
            Self::GsiStandard => "https://cyberjapandata.gsi.go.jp/xyz/std/{z}/{x}/{y}.png",
            Self::GsiPhoto => "https://cyberjapandata.gsi.go.jp/xyz/seamlessphoto/{z}/{x}/{y}.jpg",
            Self::OpenStreetMap => "https://tile.openstreetmap.org/{z}/{x}/{y}.png",
            Self::Custom => "",
        }
    }
    pub fn attribution_rule(self) -> Attribution {
        match self {
            Self::GsiPale => Attribution {
                base: "出典：国土地理院",
                extras: &[(2..=8, SHORELINE)],
            },
            Self::GsiStandard => Attribution {
                base: "出典：国土地理院",
                extras: &[
                    (5..=8, BATHYMETRY),
                    (5..=8, COAST_GUARD),
                    (5..=8, SHORELINE),
                ],
            },
            Self::GsiPhoto => Attribution {
                base: "出典：国土地理院 / GRUS画像（© Axelspace）",
                extras: &[],
            },
            Self::OpenStreetMap => Attribution {
                base: "© OpenStreetMap contributors",
                extras: &[],
            },
            Self::Custom => Attribution {
                base: "",
                extras: &[],
            },
        }
    }
    pub fn attribution(self) -> &'static str {
        self.attribution_rule().base
    }
    pub fn attribution_link(self) -> Option<&'static str> {
        match self {
            Self::GsiPale | Self::GsiStandard | Self::GsiPhoto => Some(GSI_TERMS),
            Self::OpenStreetMap => Some(OSM_COPYRIGHT),
            Self::Custom => None,
        }
    }
    pub fn terms(self) -> Option<&'static str> {
        match self {
            Self::OpenStreetMap => Some(OSM_TERMS),
            Self::Custom => None,
            _ => Some(GSI_TERMS),
        }
    }
    pub fn zooms(self) -> (u8, u8) {
        match self {
            Self::GsiPale | Self::GsiStandard => (5, 18),
            Self::GsiPhoto => (14, 18),
            Self::OpenStreetMap => (0, 19),
            Self::Custom => (0, 18),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attribution_extras_follow_zoom_ranges_and_photo_always_credits_grus() {
        for zoom in 0..=19 {
            let pale = Preset::GsiPale.attribution_rule().at_zoom(zoom);
            assert!(pale.starts_with("出典：国土地理院"));
            assert_eq!(pale.contains(SHORELINE), (2..=8).contains(&zoom));
            let standard = Preset::GsiStandard.attribution_rule().at_zoom(zoom);
            for credit in [BATHYMETRY, COAST_GUARD, SHORELINE] {
                assert_eq!(standard.contains(credit), (5..=8).contains(&zoom));
            }
            assert!(
                Preset::GsiPhoto
                    .attribution_rule()
                    .at_zoom(zoom)
                    .contains("GRUS画像（© Axelspace）")
            );
            assert_eq!(
                Preset::OpenStreetMap.attribution_rule().at_zoom(zoom),
                Preset::OpenStreetMap.attribution()
            );
        }
    }
    #[test]
    fn providers_have_fixed_urls_credits_and_zoom_ranges() {
        for (preset, layer, extension, zooms) in [
            (Preset::GsiPale, "pale", "png", (5, 18)),
            (Preset::GsiStandard, "std", "png", (5, 18)),
            (Preset::GsiPhoto, "seamlessphoto", "jpg", (14, 18)),
        ] {
            assert_eq!(
                preset.url(),
                format!(
                    "https://cyberjapandata.gsi.go.jp/xyz/{layer}/{{z}}/{{x}}/{{y}}.{extension}"
                )
            );
            assert!(preset.attribution().contains("出典：国土地理院"));
            assert_eq!(preset.attribution_link(), Some(GSI_TERMS));
            assert_eq!(preset.zooms(), zooms);
        }
        assert!(
            Preset::GsiPhoto
                .attribution()
                .contains("GRUS画像（© Axelspace）")
        );
        assert_eq!(Preset::default(), Preset::OpenStreetMap);
        assert_eq!(
            Preset::OpenStreetMap.url(),
            "https://tile.openstreetmap.org/{z}/{x}/{y}.png"
        );
        assert_eq!(
            Preset::OpenStreetMap.attribution(),
            "© OpenStreetMap contributors"
        );
        assert_eq!(
            Preset::OpenStreetMap.attribution_link(),
            Some(OSM_COPYRIGHT)
        );
        assert_eq!(Preset::OpenStreetMap.zooms(), (0, 19));
        assert_eq!(Preset::Custom.zooms(), (0, 18));
    }
}
