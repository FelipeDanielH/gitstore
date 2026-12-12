use crate::backend::Result;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{io::Read, time::Duration};

const REPOSITORY: &str = "https://github.com/FelipeDanielH/gitstore";
const API: &str = "https://api.github.com/repos/FelipeDanielH/gitstore/releases";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Beta,
}

#[derive(Clone, Copy)]
enum Platform {
    Windows,
    Ubuntu,
}

impl Platform {
    fn current() -> Result<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => Ok(Self::Windows),
            ("linux", "x86_64") => Ok(Self::Ubuntu),
            _ => Err("Gitstore no ofrece un instalador para este sistema y arquitectura.".into()),
        }
    }

    fn installer(self, version: &Version) -> String {
        match self {
            Self::Windows => format!("Gitstore-{version}-windows-x64-setup.exe"),
            Self::Ubuntu => format!("gitstore_{version}_amd64.deb"),
        }
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
}

#[derive(Debug)]
pub struct AvailableUpdate {
    pub version: Version,
    pub release_url: String,
    pub installer_url: String,
    pub installer_name: String,
}

pub fn check(channel: Channel) -> Result<Option<AvailableUpdate>> {
    let platform = Platform::current()?;
    let current = Version::parse(CURRENT_VERSION).map_err(|err| err.to_string())?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(12)))
        .user_agent(concat!("Gitstore/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut releases = Vec::new();
    let mut page = 1;
    loop {
        let response = agent
            .get(format!("{API}?per_page=100&page={page}"))
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(|err| format!("No se pudo consultar GitHub Releases. {err}"))?;
        let next = response
            .headers()
            .get("Link")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|links| {
                links
                    .split(',')
                    .any(|link| link.trim_end().ends_with("rel=\"next\""))
            });
        let body = response.into_body();
        let reader = body.into_reader().take(8 * 1024 * 1024);
        let entries: Vec<Release> = serde_json::from_reader(reader)
            .map_err(|err| format!("No se pudo leer la respuesta de GitHub. {err}"))?;
        releases.extend(entries);
        if !next {
            break;
        }
        page += 1;
    }
    select(&releases, &current, channel, platform)
}

fn select(
    releases: &[Release],
    current: &Version,
    channel: Channel,
    platform: Platform,
) -> Result<Option<AvailableUpdate>> {
    let mut found_newer = false;
    let mut best: Option<AvailableUpdate> = None;
    for release in releases.iter().filter(|release| !release.draft) {
        let tag = &release.tag_name;
        let Ok(version) = Version::parse(tag.strip_prefix('v').unwrap_or(tag)) else {
            continue;
        };
        let is_stable = !release.prerelease && version.pre.is_empty();
        let is_beta = release.prerelease && version.pre.as_str().split('.').next() == Some("beta");
        if !(is_stable || channel == Channel::Beta && is_beta)
            || !version.cmp_precedence(current).is_gt()
        {
            continue;
        }
        found_newer = true;
        let installer_name = platform.installer(&version);
        if !release.assets.iter().any(|asset| {
            asset.name == installer_name && asset.state == "uploaded" && asset.size > 0
        }) || best
            .as_ref()
            .is_some_and(|candidate| !version.cmp_precedence(&candidate.version).is_gt())
        {
            continue;
        }
        best = Some(AvailableUpdate {
            version,
            release_url: format!("{REPOSITORY}/releases/tag/{tag}"),
            installer_url: format!("{REPOSITORY}/releases/download/{tag}/{installer_name}"),
            installer_name,
        });
    }
    if best.is_none() && found_newer {
        return Err(
            "Hay una versión más nueva, pero aún no tiene un instalador para tu sistema.".into(),
        );
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool, platform: Platform) -> Release {
        let version = Version::parse(tag.trim_start_matches('v')).unwrap();
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease,
            assets: vec![Asset {
                name: platform.installer(&version),
                state: "uploaded".into(),
                size: 1,
            }],
        }
    }

    #[test]
    fn stable_and_beta_select_the_highest_eligible_version() {
        let os = Platform::Windows;
        let mut draft = release("v9.0.0", false, os);
        draft.draft = true;
        let releases = [
            release("v0.3.0-beta.10", true, os),
            release("v0.2.0", false, os),
            release("v0.3.0-beta.2", true, os),
            release("v0.4.0-alpha", true, os),
            release("v0.5.0-beta.1", false, os),
            draft,
        ];
        let current = Version::new(0, 1, 0);
        let stable = select(&releases, &current, Channel::Stable, os)
            .unwrap()
            .unwrap();
        assert_eq!(stable.version.to_string(), "0.2.0");
        let beta = select(&releases, &current, Channel::Beta, os)
            .unwrap()
            .unwrap();
        assert_eq!(beta.version.to_string(), "0.3.0-beta.10");
        assert_eq!(
            beta.installer_url,
            format!(
                "{REPOSITORY}/releases/download/v0.3.0-beta.10/Gitstore-0.3.0-beta.10-windows-x64-setup.exe"
            )
        );
    }

    #[test]
    fn changing_channels_never_offers_a_downgrade() {
        let os = Platform::Ubuntu;
        let current = Version::parse("0.3.0-beta.1").unwrap();
        let stable = release("v0.2.0", false, os);
        assert!(
            select(&[stable], &current, Channel::Stable, os)
                .unwrap()
                .is_none()
        );
        let stable = release("v0.3.0", false, os);
        let update = select(&[stable], &current, Channel::Beta, os)
            .unwrap()
            .unwrap();
        assert_eq!(update.installer_name, "gitstore_0.3.0_amd64.deb");
    }

    #[test]
    fn reports_missing_platform_assets_when_no_compatible_update_exists() {
        let windows_release = release("v0.2.0", false, Platform::Windows);
        let current = Version::new(0, 1, 0);
        assert!(
            select(
                &[windows_release],
                &current,
                Channel::Stable,
                Platform::Ubuntu
            )
            .is_err()
        );
    }

    #[test]
    fn existing_settings_default_to_stable_and_persist_channel_choice() {
        let mut settings: crate::backend::Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.update_channel, Channel::Stable);
        settings.update_channel = Channel::Beta;
        let encoded = serde_json::to_string(&settings).unwrap();
        let stored: crate::backend::Settings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(stored.update_channel, Channel::Beta);
    }
}
