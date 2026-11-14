//! Launch overrides are a separate layer from the INI saved by the game.
//! Never write the game's INI from this module.
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

fn canonical_key(key: &str) -> String {
    const KEYS: &[&str] = &[
        "Upscalers.Dx11Upscaler",
        "Upscalers.Dx12Upscaler",
        "Upscalers.VulkanUpscaler",
        "FrameGen.Enabled",
        "FrameGen.FGInput",
        "FrameGen.FGOutput",
        "FrameGen.FGNvngxReplacement",
        "FSR.UpscalerIndex",
        "FSR.Fsr4GpuSupport",
        "FSR.Fsr4ForceModel",
        "FSR.Fsr4ForceEnableInt8",
        "FSR.Fsr4Update",
        "Spoofing.StreamlineSpoofing",
        "fakenvapi.ForceReflex",
        "fakenvapi.ForceLatencyFlex",
        "fakenvapi.LatencyFlexMode",
        "Plugins.LoadAsiPlugins",
        "Menu.Scale",
        "Menu.ShortcutKey",
        "Log.LogToFile",
        "Log.LogLevel",
    ];
    KEYS.iter()
        .find(|known| known.eq_ignore_ascii_case(key))
        .copied()
        .unwrap_or(key)
        .to_owned()
}

fn fixed_file_version(bytes: &[u8]) -> Option<[u16; 4]> {
    let mut version = None;
    for block in bytes.windows(52) {
        if block[..8] != [0xbd, 0x04, 0xef, 0xfe, 0x00, 0x00, 0x01, 0x00] {
            continue;
        }
        let ms = u32::from_le_bytes(block[8..12].try_into().ok()?);
        let ls = u32::from_le_bytes(block[12..16].try_into().ok()?);
        let candidate = [(ms >> 16) as u16, ms as u16, (ls >> 16) as u16, ls as u16];
        if candidate == [0; 4] {
            continue;
        }
        if version.is_some_and(|old| old != candidate) {
            return None;
        }
        version = Some(candidate);
    }
    version
}

fn read_dll_version(path: &std::path::Path) -> Option<[u16; 4]> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    if !(64..=128 * 1024 * 1024).contains(&length) {
        return None;
    }
    let mut magic = [0; 2];
    file.read_exact(&mut magic).ok()?;
    if magic != *b"MZ" {
        return None;
    }
    file.seek(SeekFrom::Start(length.saturating_sub(4 * 1024 * 1024)))
        .ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    fixed_file_version(&tail)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeInfo {
    pub supported: bool,
    pub upgrade_supported: bool,
    pub ffx4_upgrade_supported: bool,
    pub optiscaler_version: Option<[u16; 4]>,
    pub description: String,
    pub ini_path: Option<PathBuf>,
    /// Host Proton tool and Steam compatdata paths for explicit pre-install.
    pub proton_tool_path: Option<PathBuf>,
    pub compat_data_path: Option<PathBuf>,
    pub ini: BTreeMap<String, String>,
    pub documentation: BTreeMap<String, String>,
}

impl RuntimeInfo {
    pub fn read_ini(&mut self, path: &std::path::Path) {
        let Ok(metadata) = std::fs::metadata(path) else {
            return;
        };
        if metadata.len() > 2 * 1024 * 1024 {
            return;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let (ini, documentation) = parse_ini(&text);
        if ini.contains_key("Upscalers.Dx12Upscaler") {
            self.optiscaler_version = path
                .parent()
                .and_then(|parent| read_dll_version(&parent.join("OptiScaler.dll")));
            self.ini_path = Some(path.to_owned());
            self.ini = ini;
            self.documentation = documentation;
        }
    }

    pub fn is_optiscaler_094(&self) -> bool {
        self.optiscaler_version.is_some_and(|v| v[..3] == [0, 9, 4])
    }

    pub fn declares(&self, key: &str, value: &str) -> bool {
        self.documentation.get(key).is_some_and(|doc| {
            doc.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                .any(|word| word.eq_ignore_ascii_case(value))
        })
    }

    /// Accepted enum list from the installed template, not incidental mentions
    /// such as "XeFG is not supported" elsewhere in its documentation.
    pub fn declares_enum(&self, key: &str, value: &str) -> bool {
        self.documentation.get(key).is_some_and(|doc| {
            doc.lines()
                .filter_map(|line| line.split_once(" - Default"))
                .any(|(list, _)| {
                    list.split(',')
                        .any(|item| item.trim().eq_ignore_ascii_case(value))
                })
        })
    }

    pub fn fsr4_key(&self) -> Option<&'static str> {
        ["FSR.Fsr4GpuSupport", "FSR.Fsr4ForceModel"]
            .into_iter()
            .find(|key| self.ini.contains_key(*key))
    }
}

pub fn parse_ini(text: &str) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut values = BTreeMap::new();
    let mut docs = BTreeMap::new();
    let mut section = String::new();
    let mut comments = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with(';') || line.starts_with('#') {
            comments.push(line[1..].trim().to_owned());
        } else if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_owned();
            comments.clear();
        } else if let Some((key, value)) = line.split_once('=') {
            if !section.is_empty() && !key.trim().is_empty() {
                let qualified = canonical_key(&format!("{section}.{}", key.trim()));
                values.insert(qualified.clone(), value.trim().to_owned());
                docs.insert(qualified, comments.join("\n"));
            }
            comments.clear();
        } else if !line.is_empty() {
            comments.clear();
        }
    }
    (values, docs)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptiScalerSettings {
    pub enabled: bool,
    pub enable_value: String,
    /// Only overrides from launch options. An absent key means leave the INI alone.
    pub values: BTreeMap<String, String>,
    pub dll_name: String,
    pub fsr4_upgrade: String,
    pub ffx4_upgrade: String,
    pub dxil_config: String,
    pub runtime: RuntimeInfo,
}

impl OptiScalerSettings {
    pub fn from_preferences(preferences: &HashMap<String, String>) -> Self {
        Self {
            enabled: preferences
                .get("PROTON_USE_OPTISCALER")
                .is_some_and(|v| v != "0" && !v.is_empty()),
            enable_value: preferences
                .get("PROTON_USE_OPTISCALER")
                .cloned()
                .unwrap_or_default(),
            values: preferences
                .get("PROTON_OPTISCALER_CONFIG")
                .map(|text| {
                    text.split(';')
                        .filter_map(|part| part.split_once('='))
                        .map(|(key, value)| (canonical_key(key.trim()), value.trim().to_owned()))
                        .collect()
                })
                .unwrap_or_default(),
            dll_name: preferences
                .get("PROTON_OPTISCALER_NAME")
                .cloned()
                .unwrap_or_default(),
            fsr4_upgrade: preferences
                .get("PROTON_FSR4_UPGRADE")
                .cloned()
                .unwrap_or_default(),
            ffx4_upgrade: preferences
                .get("PROTON_FFX4_UPGRADE")
                .cloned()
                .unwrap_or_default(),
            dxil_config: preferences
                .get("DXIL_SPIRV_CONFIG")
                .cloned()
                .unwrap_or_default(),
            ..Self::default()
        }
    }

    pub fn config_string(&self) -> String {
        // `auto` is an explicit reset. Do not discard it: Proton edits INIs permanently.
        let mut values = self.values.clone();
        if self.needs_legacy_int8_sdk() {
            // The 0.9.4 driver-upgrade shim can advertise FP8 on RDNA2. Use
            // the SDK's forced INT8 path instead of that separate driver hook.
            values.insert("FSR.Fsr4Update".into(), "false".into());
        }
        values
            .iter()
            .map(|(key, value)| {
                let legacy = if self.runtime.is_optiscaler_094() {
                    match (key.as_str(), value.as_str()) {
                        ("Upscalers.Dx12Upscaler", "ffx") => Some("fsr31"),
                        ("Upscalers.Dx11Upscaler" | "Upscalers.VulkanUpscaler", "ffx_12") => {
                            Some("fsr31_12")
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                format!("{key}={}", legacy.unwrap_or(value))
            })
            .collect::<Vec<_>>()
            .join(";")
    }

    pub fn effective(&self, key: &str) -> &str {
        self.values
            .get(key)
            .or_else(|| self.runtime.ini.get(key))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn needs_legacy_int8_sdk(&self) -> bool {
        self.enabled
            && self.runtime.is_optiscaler_094()
            && self
                .effective("FSR.Fsr4ForceEnableInt8")
                .eq_ignore_ascii_case("true")
    }

    pub fn effective_ffx4_upgrade(&self) -> &str {
        if self.needs_legacy_int8_sdk()
            && self.runtime.ffx4_upgrade_supported
            && ["", "1", "default"].contains(&self.ffx4_upgrade.as_str())
        {
            "4.1.1"
        } else {
            &self.ffx4_upgrade
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        if !self.runtime.supported {
            return Err(format!("OptiScaler: {}", self.runtime.description));
        }
        if self.needs_legacy_int8_sdk() && !self.runtime.ffx4_upgrade_supported {
            return Err("OptiScaler 0.9.4 com INT8 exige componentes FSR compatíveis; este Proton não permite fixar a versão FFX4. Selecione uma ferramenta com suporte a PROTON_FFX4_UPGRADE.".into());
        }
        if !self.dll_name.is_empty()
            && !["dxgi.dll", "d3d12.dll", "dbghelp.dll"].contains(&self.dll_name.as_str())
        {
            return Err(
                "Nome da DLL OptiScaler não suportado; escolha dxgi.dll, d3d12.dll ou dbghelp.dll."
                    .into(),
            );
        }
        if self
            .effective("FrameGen.Enabled")
            .eq_ignore_ascii_case("true")
        {
            for key in ["FrameGen.FGInput", "FrameGen.FGOutput"] {
                if ["", "auto", "nofg"].contains(&self.effective(key).to_ascii_lowercase().as_str())
                {
                    return Err("Para ativar a geração de quadros, selecione entrada e saída explícitas; Automático não define um par.".into());
                }
            }
        }
        let input = self.effective("FrameGen.FGInput").to_ascii_lowercase();
        let output = self.effective("FrameGen.FGOutput").to_ascii_lowercase();
        if self
            .effective("FrameGen.Enabled")
            .eq_ignore_ascii_case("true")
            && ((input == "nukems" || output == "nukems") && input != output
                || input == "nvngxfg" && output == "xefg")
        {
            return Err("Este par de entrada/saída FG não é compatível: Nukem's exige os dois lados e NVNGX não suporta XeFG como saída.".into());
        }
        Ok(())
    }

    pub fn environment(&self) -> Vec<(String, String)> {
        let mut vars = Vec::new();
        if self.enabled || !self.enable_value.is_empty() {
            let value = if self.enabled {
                if self.enable_value.is_empty() || self.enable_value == "0" {
                    "1"
                } else {
                    &self.enable_value
                }
            } else {
                "0"
            };
            vars.push(("PROTON_USE_OPTISCALER".into(), value.into()));
        }
        // Preserve the chosen overrides when disabling injection, so re-enabling
        // does not silently lose configuration. Disabling never resets an INI.
        for (key, value) in [
            ("PROTON_OPTISCALER_CONFIG", self.config_string()),
            ("PROTON_OPTISCALER_NAME", self.dll_name.clone()),
            ("PROTON_FSR4_UPGRADE", self.fsr4_upgrade.clone()),
            ("PROTON_FFX4_UPGRADE", self.effective_ffx4_upgrade().into()),
            ("DXIL_SPIRV_CONFIG", self.dxil_config.clone()),
        ] {
            if !value.is_empty() {
                vars.push((key.into(), value));
            }
        }
        vars
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_auto_and_unknown_overrides_survive_round_trip() {
        let prefs = HashMap::from([(
            "PROTON_OPTISCALER_CONFIG".into(),
            "Upscalers.Dx12Upscaler=auto;Custom.FutureOption=unlisted;Menu.Scale=1.75".into(),
        )]);
        let settings = OptiScalerSettings::from_preferences(&prefs);
        let round_trip = OptiScalerSettings::from_preferences(&HashMap::from([(
            "PROTON_OPTISCALER_CONFIG".into(),
            settings.config_string(),
        )]));
        assert_eq!(settings.values, round_trip.values);
        assert!(
            round_trip
                .config_string()
                .contains("Upscalers.Dx12Upscaler=auto")
        );
        assert!(!round_trip.config_string().contains("ForceReflex"));
    }
    #[test]
    fn framegen_requires_both_effective_endpoints_and_never_auto_enables() {
        let mut settings = OptiScalerSettings {
            enabled: true,
            runtime: RuntimeInfo {
                supported: true,
                ..Default::default()
            },
            ..Default::default()
        };
        settings
            .values
            .insert("FrameGen.FGInput".into(), "upscaler".into());
        assert!(!settings.config_string().contains("FrameGen.Enabled"));
        settings
            .values
            .insert("FrameGen.Enabled".into(), "true".into());
        assert!(settings.validate().is_err());
        settings
            .runtime
            .ini
            .insert("FrameGen.FGOutput".into(), "fsrfg".into());
        assert!(settings.validate().is_ok());
        settings
            .values
            .insert("FrameGen.FGOutput".into(), "auto".into());
        assert!(settings.validate().is_err());
    }
    #[test]
    fn schema_retains_comments_and_distinguishes_fsr_generations() {
        let text = include_str!("../../../tests/fixtures/optiscaler/current.ini");
        let (ini, documentation) = parse_ini(text);
        let runtime = RuntimeInfo {
            ini,
            documentation,
            ..Default::default()
        };
        assert_eq!(runtime.fsr4_key(), Some("FSR.Fsr4GpuSupport"));
        assert!(runtime.declares("Upscalers.VulkanUpscaler", "ffx_12"));
        assert!(!runtime.declares_enum("FrameGen.FGInput", "xefg"));
        assert!(runtime.declares_enum("FrameGen.FGOutput", "xefg"));
    }
    #[test]
    fn pinned_versions_and_shared_dxil_flags_survive() {
        let prefs = HashMap::from([
            ("PROTON_USE_OPTISCALER".into(), "0.9.4".into()),
            ("PROTON_FSR4_UPGRADE".into(), "4.0.2".into()),
            ("PROTON_FFX4_UPGRADE".into(), "4.0.2".into()),
            (
                "DXIL_SPIRV_CONFIG".into(),
                "other_flag,wmma_rdna3_workaround".into(),
            ),
        ]);
        let output: HashMap<_, _> = OptiScalerSettings::from_preferences(&prefs)
            .environment()
            .into_iter()
            .collect();
        assert_eq!(output, prefs);
        assert!(OptiScalerSettings::default().environment().is_empty());
    }
    #[test]
    fn native_or_unknown_runtime_cannot_enable_injection() {
        let mut settings = OptiScalerSettings {
            enabled: true,
            ..Default::default()
        };
        assert!(settings.validate().is_err());
        settings.enabled = false;
        assert!(settings.validate().is_ok());
    }
    #[test]
    fn ini_written_by_proton_is_case_insensitive() {
        let (ini, _) = parse_ini("[Upscalers]\ndx12upscaler=dlss\n[fakenvapi]\nforcereflex=2");
        assert_eq!(
            ini.get("Upscalers.Dx12Upscaler").map(String::as_str),
            Some("dlss")
        );
        assert_eq!(
            ini.get("fakenvapi.ForceReflex").map(String::as_str),
            Some("2")
        );
    }
    #[test]
    fn ini_values_never_become_launch_overrides() {
        let mut settings = OptiScalerSettings::default();
        settings
            .runtime
            .ini
            .insert("fakenvapi.ForceReflex".into(), "2".into());
        assert_eq!(settings.effective("fakenvapi.ForceReflex"), "2");
        assert_eq!(settings.config_string(), "");
        settings
            .values
            .insert("fakenvapi.ForceReflex".into(), "auto".into());
        assert_eq!(settings.effective("fakenvapi.ForceReflex"), "auto");
    }
    #[test]
    fn fixed_versions_reject_truncation_and_conflicting_resources() {
        let mut block = vec![0; 52];
        block[..8].copy_from_slice(&[0xbd, 0x04, 0xef, 0xfe, 0, 0, 1, 0]);
        block[8..12].copy_from_slice(&9u32.to_le_bytes());
        block[12..16].copy_from_slice(&(4u32 << 16).to_le_bytes());
        assert_eq!(fixed_file_version(&block), Some([0, 9, 4, 0]));
        assert_eq!(fixed_file_version(&block[..51]), None);
        let mut other = block.clone();
        other[12..16].copy_from_slice(&(5u32 << 16).to_le_bytes());
        block.extend(other);
        assert_eq!(fixed_file_version(&block), None);
    }

    #[test]
    fn legacy_int8_uses_compatible_sdk_only_for_known_supported_runtime() {
        let mut settings = OptiScalerSettings {
            enabled: true,
            runtime: RuntimeInfo {
                supported: true,
                ffx4_upgrade_supported: true,
                optiscaler_version: Some([0, 9, 4, 0]),
                ..Default::default()
            },
            ..Default::default()
        };
        settings
            .values
            .insert("FSR.Fsr4ForceEnableInt8".into(), "true".into());
        assert_eq!(settings.effective_ffx4_upgrade(), "4.1.1");
        assert!(settings.config_string().contains("FSR.Fsr4Update=false"));
        assert!(
            settings
                .config_string()
                .contains("FSR.Fsr4ForceEnableInt8=true")
        );
        settings.ffx4_upgrade = "4.0.2".into();
        assert_eq!(settings.effective_ffx4_upgrade(), "4.0.2");
        settings.ffx4_upgrade.clear();
        settings.runtime.optiscaler_version = Some([0, 9, 5, 0]);
        assert_eq!(settings.effective_ffx4_upgrade(), "");
        settings.runtime.optiscaler_version = None;
        assert_eq!(settings.effective_ffx4_upgrade(), "");
        settings.runtime.optiscaler_version = Some([0, 9, 4, 0]);
        settings.runtime.ffx4_upgrade_supported = false;
        assert!(settings.validate().is_err());
        settings.enabled = false;
        assert!(settings.validate().is_ok());
        assert_eq!(settings.effective_ffx4_upgrade(), "");
    }

    #[test]
    fn legacy_backend_names_are_normalized_without_changing_other_overrides() {
        let mut settings = OptiScalerSettings::default();
        settings
            .values
            .insert("Upscalers.Dx12Upscaler".into(), "ffx".into());
        settings
            .values
            .insert("Custom.Label".into(), "keep me".into());
        assert!(settings.config_string().contains("Dx12Upscaler=ffx"));
        settings.runtime.optiscaler_version = Some([0, 9, 4, 0]);
        assert!(settings.config_string().contains("Dx12Upscaler=fsr31"));
        assert!(settings.config_string().contains("Custom.Label=keep me"));
        assert_eq!(settings.values["Upscalers.Dx12Upscaler"], "ffx");
    }
}
