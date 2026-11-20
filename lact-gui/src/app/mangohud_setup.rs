//! Reversible, user-scoped MangoHud configuration helpers.
//!
//! This module deliberately does not touch the daemon or use elevated privileges.

use serde_json::Value;
use std::process::{Command, Output};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum VdfValue {
    Scalar(String),
    Object(Vec<(String, VdfValue)>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Text(String),
    Open,
    Close,
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            c if c.is_whitespace() => {}
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '{' => tokens.push(Token::Open),
            '}' => tokens.push(Token::Close),
            '"' => {
                let mut text = String::new();
                let mut escaped = false;
                let mut closed = false;
                for c in chars.by_ref() {
                    if escaped {
                        text.push(c);
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        closed = true;
                        break;
                    } else {
                        text.push(c);
                    }
                }
                if !closed {
                    return Err("unterminated quoted string".into());
                }
                tokens.push(Token::Text(text));
            }
            c => {
                let mut text = String::from(c);
                while chars
                    .peek()
                    .is_some_and(|c| !c.is_whitespace() && *c != '{' && *c != '}')
                {
                    text.push(chars.next().expect("peeked character"));
                }
                tokens.push(Token::Text(text));
            }
        }
    }
    Ok(tokens)
}

fn parse_object(
    tokens: &[Token],
    cursor: &mut usize,
    nested: bool,
) -> Result<Vec<(String, VdfValue)>, String> {
    let mut pairs = Vec::new();
    while *cursor < tokens.len() {
        if tokens[*cursor] == Token::Close {
            if !nested {
                return Err("unexpected closing brace".into());
            }
            *cursor += 1;
            return Ok(pairs);
        }
        let Token::Text(key) = tokens[*cursor].clone() else {
            return Err("expected key".into());
        };
        *cursor += 1;
        let value = match tokens.get(*cursor) {
            Some(Token::Open) => {
                *cursor += 1;
                VdfValue::Object(parse_object(tokens, cursor, true)?)
            }
            Some(Token::Text(value)) => {
                *cursor += 1;
                VdfValue::Scalar(value.clone())
            }
            _ => return Err("expected value".into()),
        };
        pairs.push((key, value));
    }
    if nested {
        Err("missing closing brace".into())
    } else {
        Ok(pairs)
    }
}

fn parse_vdf(input: &str) -> Result<VdfValue, String> {
    let tokens = tokenize(input)?;
    let mut cursor = 0;
    let root = parse_object(&tokens, &mut cursor, false)?;
    if cursor != tokens.len() {
        return Err("trailing VDF tokens".into());
    }
    Ok(VdfValue::Object(root))
}

fn serialize_vdf(value: &VdfValue) -> String {
    fn write(value: &VdfValue, depth: usize, out: &mut String) {
        if let VdfValue::Object(pairs) = value {
            for (key, value) in pairs {
                let indent = "\t".repeat(depth);
                out.push_str(&format!("{indent}\"{}\"\t", escape_vdf(key)));
                match value {
                    VdfValue::Scalar(value) => {
                        out.push_str(&format!("\"{}\"\n", escape_vdf(value)))
                    }
                    VdfValue::Object(_) => {
                        out.push_str("{\n");
                        write(value, depth + 1, out);
                        out.push_str(&format!("{indent}}}\n"));
                    }
                }
            }
        }
    }
    let mut output = String::new();
    write(value, 0, &mut output);
    output
}

fn escape_vdf(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn object_at_mut<'a>(
    mut value: &'a mut VdfValue,
    path: &[&str],
) -> Option<&'a mut Vec<(String, VdfValue)>> {
    for component in path {
        let VdfValue::Object(pairs) = value else {
            return None;
        };
        value = &mut pairs.iter_mut().find(|(key, _)| key == component)?.1;
    }
    match value {
        VdfValue::Object(pairs) => Some(pairs),
        _ => None,
    }
}

/// Returns the launch options after inserting MangoHud immediately before %command%.
pub fn transform_launch_options(existing: &str) -> String {
    transform_prefix(existing, "mangohud")
}

pub fn transform_flatpak_launch_options(existing: &str) -> String {
    const WRAPPER: &str = "\"$XDG_CONFIG_HOME/MangoHud/emberhud\"";
    let tokens = shell_tokens(existing);
    if tokens
        .iter()
        .any(|(_, _, word)| word.ends_with("/MangoHud/emberhud"))
    {
        return existing.to_owned();
    }
    if let Some((start, end, _word)) = tokens
        .iter()
        .find(|(_, _, word)| word.eq_ignore_ascii_case("MANGOHUD=1"))
    {
        let mut transformed = existing.to_owned();
        // Keep environment assignments in front of the wrapper. Replacing
        // MANGOHUD=1 with the wrapper makes the remaining assignments ordinary
        // arguments, so neither the wrapper nor the game receives them.
        let command = tokens
            .iter()
            .find(|(_, _, word)| word.eq_ignore_ascii_case("%command%"));
        if let Some((command_start, _, _)) = command {
            transformed.insert_str(*command_start, &format!("{WRAPPER} "));
            return transformed;
        }
        transformed.replace_range(*start..*end, &format!("MANGOHUD=1 {WRAPPER}"));
        return transformed;
    }
    let command = tokens
        .iter()
        .find(|(_, _, word)| word.eq_ignore_ascii_case("%command%"));
    if let Some((start, end, _)) = command {
        let mut transformed = existing.to_owned();
        transformed.replace_range(*start..*end, &format!("{WRAPPER} %command%"));
        transformed
    } else if existing.trim().is_empty() {
        format!("{WRAPPER} %command%")
    } else {
        format!("{existing} {WRAPPER} %command%")
    }
}

const LEGACY_STEAM_WRAPPER: &[u8] = b"#!/bin/sh\nexport MANGOHUD=1\nexec \"$@\"\n";
const STEAM_WRAPPER: &[u8] = include_bytes!("emberhud.sh");
const PRE_BRAND_STEAM_WRAPPER: &[u8] = include_bytes!("emberhud-legacy.sh");
const BUNDLED_MANGOHUD_RUNTIME: &str = "embermangohud-runtime-v0.8.4-multiarch";
const BUNDLED_VKBASALT_RUNTIME: &str = "embervkbasalt-runtime-v0.3.2.11-multiarch";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VkBasaltReshadeEffect {
    pub name: &'static str,
    pub file: &'static str,
}

/// ReShade FX files exposed by the per-game vkBasalt selector.
pub const VK_BASALT_RESHADE_EFFECTS: &[VkBasaltReshadeEffect] = &[
    VkBasaltReshadeEffect {
        name: "3DFX",
        file: "3DFX.fx",
    },
    VkBasaltReshadeEffect {
        name: "AdaptiveFog",
        file: "AdaptiveFog.fx",
    },
    VkBasaltReshadeEffect {
        name: "AdaptiveSharpen",
        file: "AdaptiveSharpen.fx",
    },
    VkBasaltReshadeEffect {
        name: "AmbientLight",
        file: "AmbientLight.fx",
    },
    VkBasaltReshadeEffect {
        name: "ASCII",
        file: "ASCII.fx",
    },
    VkBasaltReshadeEffect {
        name: "AspectRatio",
        file: "AspectRatio.fx",
    },
    VkBasaltReshadeEffect {
        name: "Bloom",
        file: "Bloom.fx",
    },
    VkBasaltReshadeEffect {
        name: "Border",
        file: "Border.fx",
    },
    VkBasaltReshadeEffect {
        name: "Cartoon",
        file: "Cartoon.fx",
    },
    VkBasaltReshadeEffect {
        name: "Chromakey",
        file: "Chromakey.fx",
    },
    VkBasaltReshadeEffect {
        name: "ChromaticAberration",
        file: "ChromaticAberration.fx",
    },
    VkBasaltReshadeEffect {
        name: "CinematicDOF",
        file: "CinematicDOF.fx",
    },
    VkBasaltReshadeEffect {
        name: "Clarity",
        file: "Clarity.fx",
    },
    VkBasaltReshadeEffect {
        name: "ColorMatrix",
        file: "ColorMatrix.fx",
    },
    VkBasaltReshadeEffect {
        name: "Colourfulness",
        file: "Colourfulness.fx",
    },
    VkBasaltReshadeEffect {
        name: "CRT",
        file: "CRT.fx",
    },
    VkBasaltReshadeEffect {
        name: "Curves",
        file: "Curves.fx",
    },
    VkBasaltReshadeEffect {
        name: "Daltonize",
        file: "Daltonize.fx",
    },
    VkBasaltReshadeEffect {
        name: "Deband",
        file: "Deband.fx",
    },
    VkBasaltReshadeEffect {
        name: "Denoise",
        file: "Denoise.fx",
    },
    VkBasaltReshadeEffect {
        name: "Depth3D",
        file: "Depth3D.fx",
    },
    VkBasaltReshadeEffect {
        name: "DepthHaze",
        file: "DepthHaze.fx",
    },
    VkBasaltReshadeEffect {
        name: "DisplayDepth",
        file: "DisplayDepth.fx",
    },
    VkBasaltReshadeEffect {
        name: "DOF",
        file: "DOF.fx",
    },
    VkBasaltReshadeEffect {
        name: "DPX",
        file: "DPX.fx",
    },
    VkBasaltReshadeEffect {
        name: "Emphasize",
        file: "Emphasize.fx",
    },
    VkBasaltReshadeEffect {
        name: "EyeAdaption",
        file: "EyeAdaption.fx",
    },
    VkBasaltReshadeEffect {
        name: "FakeHDR",
        file: "FakeHDR.fx",
    },
    VkBasaltReshadeEffect {
        name: "FakeMotionBlur",
        file: "FakeMotionBlur.fx",
    },
    VkBasaltReshadeEffect {
        name: "FilmGrain",
        file: "FilmGrain.fx",
    },
    VkBasaltReshadeEffect {
        name: "FilmGrain2",
        file: "FilmGrain2.fx",
    },
    VkBasaltReshadeEffect {
        name: "FilmicAnamorphSharpen",
        file: "FilmicAnamorphSharpen.fx",
    },
    VkBasaltReshadeEffect {
        name: "FilmicPass",
        file: "FilmicPass.fx",
    },
    VkBasaltReshadeEffect {
        name: "FineSharp",
        file: "FineSharp.fx",
    },
    VkBasaltReshadeEffect {
        name: "GaussianBlur",
        file: "GaussianBlur.fx",
    },
    VkBasaltReshadeEffect {
        name: "Glitch",
        file: "Glitch.fx",
    },
    VkBasaltReshadeEffect {
        name: "HighPassSharpen",
        file: "HighPassSharpen.fx",
    },
    VkBasaltReshadeEffect {
        name: "HQ4X",
        file: "HQ4X.fx",
    },
    VkBasaltReshadeEffect {
        name: "HSLShift",
        file: "HSLShift.fx",
    },
    VkBasaltReshadeEffect {
        name: "Layer",
        file: "Layer.fx",
    },
    VkBasaltReshadeEffect {
        name: "Levels",
        file: "Levels.fx",
    },
    VkBasaltReshadeEffect {
        name: "LevelsPlus",
        file: "LevelsPlus.fx",
    },
    VkBasaltReshadeEffect {
        name: "LiftGammaGain",
        file: "LiftGammaGain.fx",
    },
    VkBasaltReshadeEffect {
        name: "LightDoF",
        file: "LightDoF.fx",
    },
    VkBasaltReshadeEffect {
        name: "LumaSharpen",
        file: "LumaSharpen.fx",
    },
    VkBasaltReshadeEffect {
        name: "MagicBloom",
        file: "MagicBloom.fx",
    },
    VkBasaltReshadeEffect {
        name: "Monochrome",
        file: "Monochrome.fx",
    },
    VkBasaltReshadeEffect {
        name: "MultiLUT",
        file: "MultiLUT.fx",
    },
    VkBasaltReshadeEffect {
        name: "MXAO",
        file: "MXAO.fx",
    },
    VkBasaltReshadeEffect {
        name: "NightVision",
        file: "NightVision.fx",
    },
    VkBasaltReshadeEffect {
        name: "Nostalgia",
        file: "Nostalgia.fx",
    },
    VkBasaltReshadeEffect {
        name: "PerfectPerspective",
        file: "PerfectPerspective.fx",
    },
    VkBasaltReshadeEffect {
        name: "PPFX_Bloom",
        file: "PPFX_Bloom.fx",
    },
    VkBasaltReshadeEffect {
        name: "PPFX_Godrays",
        file: "PPFX_Godrays.fx",
    },
    VkBasaltReshadeEffect {
        name: "PPFX_SSDO",
        file: "PPFX_SSDO.fx",
    },
    VkBasaltReshadeEffect {
        name: "Prism",
        file: "Prism.fx",
    },
    VkBasaltReshadeEffect {
        name: "ReflectiveBumpMapping",
        file: "ReflectiveBumpMapping.fx",
    },
    VkBasaltReshadeEffect {
        name: "Sepia",
        file: "Sepia.fx",
    },
    VkBasaltReshadeEffect {
        name: "Splitscreen",
        file: "Splitscreen.fx",
    },
    VkBasaltReshadeEffect {
        name: "StageDepth",
        file: "StageDepth.fx",
    },
    VkBasaltReshadeEffect {
        name: "SurfaceBlur",
        file: "SurfaceBlur.fx",
    },
    VkBasaltReshadeEffect {
        name: "Technicolor",
        file: "Technicolor.fx",
    },
    VkBasaltReshadeEffect {
        name: "Technicolor2",
        file: "Technicolor2.fx",
    },
    VkBasaltReshadeEffect {
        name: "TiltShift",
        file: "TiltShift.fx",
    },
    VkBasaltReshadeEffect {
        name: "Tonemap",
        file: "Tonemap.fx",
    },
    VkBasaltReshadeEffect {
        name: "TriDither",
        file: "TriDither.fx",
    },
    VkBasaltReshadeEffect {
        name: "UIDetect",
        file: "UIDetect.fx",
    },
    VkBasaltReshadeEffect {
        name: "UIMask",
        file: "UIMask.fx",
    },
    VkBasaltReshadeEffect {
        name: "Vibrance",
        file: "Vibrance.fx",
    },
    VkBasaltReshadeEffect {
        name: "Vignette",
        file: "Vignette.fx",
    },
];

/// Copies the MangoHud build shipped by Adrenalina into the launcher's
/// user-writable config area. Steam Flatpak cannot see another Flatpak's /app,
/// so the game needs a private copy inside Steam's own filesystem namespace.
pub fn ensure_bundled_mangohud(
    home: &Path,
    launcher: &str,
    flatpak: bool,
) -> Result<PathBuf, String> {
    if !flatpak {
        let output = if launcher == "com.valvesoftware.Steam" {
            native_steam_program("sh", &["-c", "command -v mangohud >/dev/null"])
        } else {
            host_program("sh", &["-c", "command -v mangohud >/dev/null"])
        }
        .map_err(|error| format!("Instale o MangoHud no host: {error}"))?;
        if !output.status.success() {
            return Err("MangoHud do host não pôde iniciar.".into());
        }
        return Ok(PathBuf::from("/usr"));
    }
    check_bundled_runtime(launcher)?;
    let source = Path::new("/app/mangohud");
    verify_elf_class(&source.join("lib/x86_64-linux-gnu/libMangoHud.so"), 2)?;
    verify_elf_class(&source.join("lib/i386-linux-gnu/libMangoHud.so"), 1)?;
    for required in [
        "bin/mangohud",
        "bin/mangoapp",
        "lib/x86_64-linux-gnu/libMangoHud.so",
        "lib/i386-linux-gnu/libMangoHud.so",
    ] {
        if !source.join(required).is_file() {
            return Err(format!(
                "O pacote Adrenalina não contém MangoHud ({required}); atualize o próprio Adrenalina."
            ));
        }
    }

    let config = super::gamescope_setup::launcher_config_dir(home, launcher, flatpak);
    fs::create_dir_all(&config).map_err(|error| format!("{}: {error}", config.display()))?;
    let destination = config.join(BUNDLED_MANGOHUD_RUNTIME);
    if !destination.join("bin/mangohud").is_file()
        || !destination.join("bin/mangoapp").is_file()
        || !destination
            .join("lib/x86_64-linux-gnu/libMangoHud.so")
            .is_file()
    {
        if destination.exists() {
            return Err(format!(
                "{} está incompleto; remova essa pasta do Adrenalina e aplique novamente.",
                destination.display()
            ));
        }
        let staging = config.join(format!(
            ".{BUNDLED_MANGOHUD_RUNTIME}-{}",
            std::process::id()
        ));
        fs::create_dir(&staging).map_err(|error| format!("{}: {error}", staging.display()))?;
        let result = Command::new("cp")
            .arg("-a")
            .arg(source.join("."))
            .arg(&staging)
            .output()
            .map_err(|error| format!("Falha ao copiar MangoHud: {error}"))?;
        if !result.status.success() {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!(
                "Falha ao copiar MangoHud: {}",
                String::from_utf8_lossy(&result.stderr).trim()
            ));
        }

        // The upstream launcher and Vulkan layer manifest contain build-time
        // absolute paths. Repoint both to the copied runtime before exposing it.
        for relative in [
            "bin/mangohud",
            "share/vulkan/implicit_layer.d/MangoHud.x86_64.json",
            "share/vulkan/implicit_layer.d/MangoHud.x86.json",
        ] {
            let path = staging.join(relative);
            if !path.is_file() {
                continue;
            }
            let text = fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let rewritten = text.replace("/app/mangohud", &destination.display().to_string());
            fs::write(&path, rewritten).map_err(|error| format!("{}: {error}", path.display()))?;
        }
        fs::rename(&staging, &destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?;
    }
    verify_elf_class(&destination.join("lib/i386-linux-gnu/libMangoHud.so"), 1)?;
    Ok(destination)
}

/// Copies Adrenalina's vkBasalt Vulkan layer into the target launcher's
/// filesystem. A Flatpak game cannot load libraries from this app's /app.
pub fn ensure_bundled_vkbasalt(
    home: &Path,
    launcher: &str,
    flatpak: bool,
) -> Result<PathBuf, String> {
    if !flatpak {
        ensure_host_vkbasalt(launcher == "com.valvesoftware.Steam")?;
        return ensure_vkbasalt_assets(home, launcher, false);
    }
    check_bundled_runtime(launcher)?;
    let source = Path::new("/app/vkbasalt");
    verify_elf_class(
        &source.join("lib/x86_64-linux-gnu/vkbasalt/libvkbasalt.so"),
        2,
    )?;
    verify_elf_class(
        &source.join("lib/i386-linux-gnu/vkbasalt/libvkbasalt.so"),
        1,
    )?;
    for required in [
        "lib/x86_64-linux-gnu/vkbasalt/libvkbasalt.so",
        "lib/i386-linux-gnu/vkbasalt/libvkbasalt.so",
        "share/vulkan/implicit_layer.d/vkBasalt.json",
        "etc/vkBasalt/vkBasalt.conf",
        "share/reshade-shaders/Shaders/ReShade.fxh",
    ] {
        if !source.join(required).is_file() {
            return Err(format!(
                "O pacote Adrenalina não contém vkBasalt ({required}); atualize o próprio Adrenalina."
            ));
        }
    }

    let config = super::gamescope_setup::launcher_config_dir(home, launcher, flatpak);
    fs::create_dir_all(&config).map_err(|error| format!("{}: {error}", config.display()))?;
    let destination = config.join(BUNDLED_VKBASALT_RUNTIME);
    if !destination
        .join("share/vulkan/implicit_layer.d/vkBasalt.json")
        .is_file()
        || !destination
            .join("lib/x86_64-linux-gnu/vkbasalt/libvkbasalt.so")
            .is_file()
    {
        if destination.exists() {
            return Err(format!(
                "{} está incompleto; remova essa pasta do Adrenalina e aplique novamente.",
                destination.display()
            ));
        }
        let staging = config.join(format!(
            ".{BUNDLED_VKBASALT_RUNTIME}-{}",
            std::process::id()
        ));
        fs::create_dir(&staging).map_err(|error| format!("{}: {error}", staging.display()))?;
        let result = Command::new("cp")
            .arg("-a")
            .arg(source.join("."))
            .arg(&staging)
            .output()
            .map_err(|error| format!("Falha ao copiar vkBasalt: {error}"))?;
        if !result.status.success() {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!(
                "Falha ao copiar vkBasalt: {}",
                String::from_utf8_lossy(&result.stderr).trim()
            ));
        }

        let manifest = staging.join("share/vulkan/implicit_layer.d/vkBasalt.json");
        let text = fs::read_to_string(&manifest)
            .map_err(|error| format!("{}: {error}", manifest.display()))?;
        let rewritten = text.replace("/app/vkbasalt", &destination.display().to_string());
        fs::write(&manifest, rewritten)
            .map_err(|error| format!("{}: {error}", manifest.display()))?;
        fs::rename(&staging, &destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?;
    }
    verify_elf_class(
        &destination.join("lib/i386-linux-gnu/vkbasalt/libvkbasalt.so"),
        1,
    )?;
    Ok(destination)
}

fn verify_elf_class(path: &Path, class: u8) -> Result<(), String> {
    use std::io::Read;
    let mut header = [0; 5];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|error| {
            format!(
                "Componente gráfico ausente/incompleto em {}: {error}",
                path.display()
            )
        })?;
    if &header[..4] != b"\x7fELF" || header[4] != class {
        return Err(format!(
            "Arquitetura incorreta em {} (ELF{} exigido).",
            path.display(),
            if class == 1 { 32 } else { 64 }
        ));
    }
    Ok(())
}

/// Resources are shader source/text files; native games load their distro's layer.
fn ensure_vkbasalt_assets(home: &Path, launcher: &str, flatpak: bool) -> Result<PathBuf, String> {
    let config = super::gamescope_setup::launcher_config_dir(home, launcher, flatpak);
    let destination = config.join("embervkbasalt-shaders-v1");
    let target = destination.join("share/reshade-shaders");
    if !target.join("Shaders/ReShade.fxh").is_file() {
        fs::create_dir_all(&target).map_err(|error| error.to_string())?;
        let output = Command::new("cp")
            .args(["-a", "/app/vkbasalt/share/reshade-shaders/."])
            .arg(&target)
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into());
        }
    }
    Ok(destination)
}

fn ensure_host_vkbasalt(steam: bool) -> Result<(), String> {
    let (found64, found32) = vkbasalt_architectures(steam)?;
    if !found64 {
        return Err("Não encontrei uma camada vkBasalt ELF64 carregável no host. Instale o pacote vkBasalt da sua distribuição. Jogos de 32 bits também precisam da biblioteca ELF32 (lib32/multilib).".into());
    }
    if !found32 {
        tracing::warn!(
            "vkBasalt ELF64 está disponível no host, mas a biblioteca ELF32 não foi encontrada; jogos de 32 bits não terão a camada de pós-processamento."
        );
    }
    Ok(())
}

pub(crate) fn host_vkbasalt_architectures() -> Result<(bool, bool), String> {
    vkbasalt_architectures(false)
}

fn steam_vkbasalt_architectures() -> Result<(bool, bool), String> {
    vkbasalt_architectures(true)
}

fn vkbasalt_architectures(steam: bool) -> Result<(bool, bool), String> {
    let script = r#"found64=0
found32=0
for directory in "$HOME/.local/share/vulkan/implicit_layer.d" /etc/vulkan/implicit_layer.d /usr/local/share/vulkan/implicit_layer.d /usr/share/vulkan/implicit_layer.d; do
        for manifest in "$directory"/*.json; do
            [ -r "$manifest" ] || continue
            grep -q 'VK_LAYER_VKBASALT_post_processing' "$manifest" || continue
            library=$(sed -n 's/.*"library_path"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$manifest" | head -n 1)
            [ -n "$library" ] || continue
            case "$library" in
                *'$LIB'*)
                    prefix=${library%%'$LIB'*}
                    suffix=${library#*'$LIB'}
                    candidates="$(printf '%s\n' lib/x86_64-linux-gnu lib/i386-linux-gnu lib64 lib | while read -r component; do printf '%s%s%s\n' "$prefix" "$component" "$suffix"; done)"
                    ;;
                /*) candidates=$library ;;
                *) candidates="$(dirname "$manifest")/$library" ;;
            esac
            while IFS= read -r candidate; do
                [ -r "$candidate" ] || continue
                elf_class=$(od -An -t u1 -j 4 -N 1 "$candidate" 2>/dev/null | tr -d ' ')
                case "$elf_class" in
                    2) found64=1 ;;
                    1) found32=1 ;;
                esac
            done <<EOF_LIBRARIES
$candidates
EOF_LIBRARIES
        done
    done
    printf 'ELF64=%s\nELF32=%s\n' "$found64" "$found32"
    exit 0"#;
    let output = if steam {
        native_steam_program("sh", &["-c", script])
    } else {
        host_program("sh", &["-c", script])
    }
    .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let availability = String::from_utf8_lossy(&output.stdout);
    let available = |arch: &str| availability.lines().any(|line| line == format!("{arch}=1"));
    Ok((available("ELF64"), available("ELF32")))
}

/// A copied binary may only run in the Freedesktop base it was built against.
pub(crate) fn check_bundled_runtime(launcher: &str) -> Result<(), String> {
    let output =
        host_flatpak(&["info", "--show-runtime", launcher]).map_err(|error| error.to_string())?;
    let runtime = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || runtime.trim() != "org.freedesktop.Platform/x86_64/26.08" {
        return Err(format!(
            "O runtime de {launcher} ({}) não é compatível com os componentes 26.08 deste Adrenalina. Use os componentes VulkanLayer da mesma versão do launcher; os binários não foram copiados.",
            runtime.trim()
        ));
    }
    Ok(())
}

fn install_steam_flatpak_wrapper(
    home: &Path,
    backup_dir: &Path,
    backups: &mut Vec<BackupRecord>,
) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let path = home.join(".var/app/com.valvesoftware.Steam/config/MangoHud/emberhud");
    if path.exists() {
        let existing = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        if !is_adrenalina_steam_wrapper(&existing) {
            return Err(format!(
                "{} já existe e não pertence ao Adrenalina; não foi substituído",
                path.display()
            ));
        }
        if existing != STEAM_WRAPPER {
            save_backup(&path, backup_dir, backups)?;
            atomic_write(&path, STEAM_WRAPPER)?;
        }
    } else {
        save_backup(&path, backup_dir, backups)?;
        atomic_write(&path, STEAM_WRAPPER)?;
    }
    let mut permissions = fs::metadata(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let metadata = fs::metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Err(format!(
            "O helper da Steam Flatpak não ficou executável em {}; a opção de lançamento não foi aplicada.",
            path.display()
        ));
    }
    Ok(())
}

fn is_adrenalina_steam_wrapper(contents: &[u8]) -> bool {
    contents == STEAM_WRAPPER
        || contents == LEGACY_STEAM_WRAPPER
        || contents == PRE_BRAND_STEAM_WRAPPER
        // Older Adrenalina builds generated this helper with a runtime path
        // that differs between releases. Keep recognizing our ownership marker
        // so upgrades can back it up and replace it with the current wrapper.
        || contents
            .windows(b"# Adrenalina launcher:".len())
            .any(|window| window == b"# Adrenalina launcher:")
}

/// Upgrade Adrenalina-owned helpers. Never edits Steam VDF files
/// or enables measurement for additional games. Runs on the library scan worker.
pub fn migrate_owned_steam_wrapper(home: &Path) -> Result<(), String> {
    let path = home.join(".var/app/com.valvesoftware.Steam/config/MangoHud/emberhud");
    match fs::read(&path) {
        Ok(existing) if existing != STEAM_WRAPPER && is_adrenalina_steam_wrapper(&existing) => {
            ensure_bundled_mangohud(home, "com.valvesoftware.Steam", true)?;
            let backup_dir = data_dir(home)
                .join("wrapper-migrations")
                .join(timestamp().to_string());
            fs::create_dir_all(&backup_dir).map_err(|error| error.to_string())?;
            install_steam_flatpak_wrapper(home, &backup_dir, &mut Vec::new())?;
            tracing::info!(backup = %backup_dir.display(), "upgraded Adrenalina helper for OpenGL support");
            Ok(())
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn transform_prefix(existing: &str, prefix: &str) -> String {
    let tokens = shell_tokens(existing);
    if tokens
        .iter()
        .any(|(_, _, word)| word.eq_ignore_ascii_case("mangohud"))
    {
        return existing.to_owned();
    }
    if prefix == "MANGOHUD=1"
        && tokens
            .iter()
            .any(|(_, _, word)| word.eq_ignore_ascii_case("MANGOHUD=1"))
    {
        return existing.to_owned();
    }
    if let Some((start, _, _)) = tokens
        .iter()
        .find(|(_, _, word)| word.eq_ignore_ascii_case("%command%"))
    {
        let mut transformed = existing.to_owned();
        transformed.insert_str(*start, &format!("{prefix} "));
        return transformed;
    }
    if existing.trim().is_empty() {
        return format!("{prefix} %command%");
    }
    let separator = if existing.chars().last().is_some_and(char::is_whitespace) {
        ""
    } else {
        " "
    };
    format!("{existing}{separator}{prefix} %command%")
}

pub(super) fn shell_tokens(input: &str) -> Vec<(usize, usize, String)> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut start = None;
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in input.char_indices() {
        if start.is_none() && !ch.is_whitespace() {
            start = Some(index);
        }
        if escaped {
            word.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                word.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !word.is_empty() {
                tokens.push((
                    start.take().unwrap_or(index),
                    index,
                    std::mem::take(&mut word),
                ));
            }
        } else {
            word.push(ch);
        }
    }
    if escaped {
        word.push('\\');
    }
    if !word.is_empty() {
        tokens.push((start.unwrap_or(input.len()), input.len(), word));
    }
    tokens
}

pub fn merge_mangohud_config(existing: &str, log_dir: &Path) -> String {
    let mut lines: Vec<String> = existing.lines().map(str::to_owned).collect();
    let required = [
        (
            "output_folder",
            format!("output_folder={}", log_dir.display()),
        ),
        ("autostart_log", "autostart_log=1".into()),
        ("log_interval", "log_interval=100".into()),
        ("fps", "fps".into()),
        ("frametime", "frametime".into()),
        ("alpha", "alpha=0".into()),
        ("background_alpha", "background_alpha=0".into()),
    ];
    for (key, value) in required {
        let mut found = false;
        for line in &mut lines {
            let trimmed = line.trim();
            if trimmed
                .split('=')
                .next()
                .is_some_and(|candidate| candidate.trim().eq_ignore_ascii_case(key))
            {
                *line = value.clone();
                found = true;
                break;
            }
        }
        if !found {
            lines.push(value);
        }
    }
    format!("{}\n", lines.join("\n"))
}

#[derive(Clone, Debug)]
pub struct GameTarget {
    pub title: String,
    pub steam_app_id: Option<String>,
    /// Installation that owns this game. Never infer one from AppID when both Steams exist.
    pub steam_root: Option<PathBuf>,
    pub heroic_id: Option<String>,
    /// Shortcut launch options are stored in binary shortcuts.vdf for one user.
    pub steam_shortcut: bool,
    pub steam_shortcut_user: Option<String>,
}

/// Checks launcher configuration from a worker thread before offering setup again.
pub fn is_game_configured(home: &Path, target: &GameTarget) -> bool {
    if let Some(app_id) = target.steam_app_id.as_deref() {
        if !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        for path in target_steam_config_paths(home, target).unwrap_or_default() {
            let Ok((mut root, _)) = load_steam_launch_config(&path, target) else {
                continue;
            };
            let Some(apps) = object_at_mut(
                &mut root,
                &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"],
            ) else {
                continue;
            };
            let Some((_, VdfValue::Object(fields))) = apps.iter().find(|(key, _)| key == app_id)
            else {
                continue;
            };
            let Some((_, VdfValue::Scalar(stored_options))) =
                fields.iter().find(|(key, _)| key == "LaunchOptions")
            else {
                continue;
            };
            let Ok(options) = read_steam_launch_profile(
                home,
                is_steam_flatpak_config(&path),
                &target.title,
                app_id,
                stored_options,
            ) else {
                continue;
            };
            if launch_options_enable_mangohud(&options) {
                // Upgrade the previous app-owned shared output folder when
                // Steam is closed; leave custom user logging paths alone.
                let old_folder = format!("output_folder={}", home.join("mangologs").display());
                let legacy_output = shell_tokens(&options).iter().any(|(_, _, word)| {
                    word.strip_prefix("MANGOHUD_CONFIG=")
                        .is_some_and(|config| config.split(',').any(|field| field == old_folder))
                });
                if legacy_output {
                    return false;
                }
                return true;
            }
        }
    }
    if let Some(id) = target.heroic_id.as_deref() {
        if id.is_empty()
            || !id
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
            || id == "."
            || id == ".."
        {
            return false;
        }
        for path in [
            home.join(format!(
                ".var/app/com.heroicgameslauncher.hgl/config/heroic/GamesConfig/{id}.json"
            )),
            home.join(format!(".config/heroic/GamesConfig/{id}.json")),
        ] {
            let Ok(text) = fs::read_to_string(path) else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if value
                .get(id)
                .and_then(|game| game.get("showMangohud"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                return true;
            }
        }
    }
    false
}

fn launch_options_enable_mangohud(options: &str) -> bool {
    shell_tokens(options).iter().any(|(_, _, word)| {
        word.eq_ignore_ascii_case("mangohud")
            || word.eq_ignore_ascii_case("MANGOHUD=1")
            || word.ends_with("/MangoHud/emberhud")
    })
}

#[derive(Clone, Debug, Default)]
pub struct ApplyResult {
    pub configured: usize,
    pub already_configured: usize,
    pub failures: Vec<String>,
    pub backup_dir: Option<PathBuf>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct BackupRecord {
    destination: PathBuf,
    backup: Option<PathBuf>,
}

fn data_dir(home: &Path) -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"))
        .join("ember-gpu/mangohud-backups")
}

fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
}

fn with_permission_hint(path: &Path, error: String) -> String {
    let lower = error.to_ascii_lowercase();
    if lower.contains("permission denied")
        || lower.contains("read-only file system")
        || lower.contains("error 30")
    {
        format!(
            "{error}. Permita esta pasta no Flatpak com: flatpak override --user --filesystem={}:rw io.github.HawkofLight.EmberGPU",
            path.parent().unwrap_or(path).display()
        )
    } else {
        error
    }
}

fn host_flatpak(args: &[&str]) -> std::io::Result<Output> {
    host_program("flatpak", args)
}

pub(crate) fn host_program(program: &str, args: &[&str]) -> std::io::Result<Output> {
    if std::env::var_os("FLATPAK_ID").is_some() {
        Command::new("flatpak-spawn")
            .arg("--host")
            .arg(program)
            .args(args)
            .output()
    } else {
        Command::new(program).args(args).output()
    }
}

/// Creates MangoHud's shared log directory on the host and verifies that this
/// process sees the exact same directory through its Flatpak filesystem grant.
pub fn ensure_shared_mangohud_log_dir(log_dir: &Path) -> Result<(), String> {
    if std::env::var_os("FLATPAK_ID").is_none() {
        fs::create_dir_all(log_dir).map_err(|error| format!("{}: {error}", log_dir.display()))?;
        return Ok(());
    }

    let path = log_dir
        .to_str()
        .ok_or_else(|| format!("Caminho de logs inválido: {}", log_dir.display()))?;
    let create = host_program("mkdir", &["-p", path])
        .map_err(|error| format!("Não foi possível criar a pasta de logs no host: {error}"))?;
    if !create.status.success() {
        return Err(format!(
            "Falha ao criar a pasta de logs no host: {}",
            String::from_utf8_lossy(&create.stderr).trim()
        ));
    }

    let marker = log_dir.join(format!(
        ".adrenalina-log-check-{}-{}",
        std::process::id(),
        timestamp()
    ));
    let marker_path = marker
        .to_str()
        .ok_or_else(|| format!("Caminho de verificação inválido: {}", marker.display()))?;
    let touch = host_program("touch", &[marker_path])
        .map_err(|error| format!("Não foi possível verificar a pasta de logs no host: {error}"))?;
    if !touch.status.success() {
        return Err(format!(
            "Falha ao criar marcador de logs no host: {}",
            String::from_utf8_lossy(&touch.stderr).trim()
        ));
    }

    let visible_in_sandbox = fs::metadata(&marker).is_ok();
    let _ = host_program("rm", &["-f", marker_path]);
    if !visible_in_sandbox {
        return Err(format!(
            "A pasta {} foi criada no host, mas não está montada neste sandbox. Feche e reabra o Adrenalina para ativar o acesso aos logs.",
            log_dir.display()
        ));
    }
    Ok(())
}

fn runtime_listing_has_mangohud(runtime: &str, listing: &str) -> bool {
    let parts: Vec<_> = runtime
        .trim()
        .trim_start_matches("runtime/")
        .split('/')
        .collect();
    let [_, arch, branch] = parts.as_slice() else {
        return false;
    };
    let expected = format!("runtime/org.freedesktop.Platform.VulkanLayer.MangoHud/{arch}/{branch}");
    listing.split_whitespace().any(|word| word == expected)
}

fn runtime_has_mangohud(runtime: &str) -> bool {
    // Ask Flatpak which extensions it selects: user extensions may be selected
    // for a system runtime. Application installation scope alone proves nothing.
    host_flatpak(&["info", "--show-extensions", runtime.trim()])
        .ok()
        .filter(|output| output.status.success())
        .is_some_and(|output| {
            runtime_listing_has_mangohud(runtime, &String::from_utf8_lossy(&output.stdout))
        })
}

pub fn ensure_launcher_extension(app_id: &str, home: &Path) -> Result<String, String> {
    let runtime = host_flatpak(&["info", "--show-runtime", app_id])
        .map_err(|error| format!("Não foi possível consultar o runtime de {app_id}: {error}"))?;
    if !runtime.status.success() {
        return Err(String::from_utf8_lossy(&runtime.stderr).trim().to_owned());
    }
    let runtime_ref = String::from_utf8_lossy(&runtime.stdout);
    let branch = runtime_ref
        .trim()
        .rsplit('/')
        .next()
        .filter(|value| !value.is_empty())
        .ok_or("Não foi possível determinar a versão do runtime Steam")?;
    let extension_is_installed_for_branch = runtime_has_mangohud(&runtime_ref);
    if extension_is_installed_for_branch {
        let log_dir = home.join("mangologs");
        let permission = format!("--filesystem={}:rw", log_dir.display());
        let override_result =
            host_flatpak(&["override", "--user", &permission, app_id]).map_err(|error| {
                format!("Extensão pronta, mas não foi possível liberar os logs: {error}")
            })?;
        if !override_result.status.success() {
            return Err(format!(
                "Extensão pronta, mas falhou a permissão de log: {}",
                String::from_utf8_lossy(&override_result.stderr).trim()
            ));
        }
        return Ok(format!(
            "Extensão MangoHud já instalada para o runtime {branch}."
        ));
    }
    let remotes =
        host_flatpak(&["remotes", "--columns=name"]).map_err(|error| error.to_string())?;
    if !String::from_utf8_lossy(&remotes.stdout)
        .lines()
        .any(|line| line.trim() == "flathub")
    {
        return Err(
            "O remoto Flathub não está configurado. Adicione o Flathub e tente novamente.".into(),
        );
    }
    let ref_name = format!("org.freedesktop.Platform.VulkanLayer.MangoHud//{branch}");
    let install = host_flatpak(&[
        "install",
        "--user",
        "--noninteractive",
        "--assumeyes",
        "flathub",
        &ref_name,
    ])
    .map_err(|error| format!("Falha ao iniciar a instalação de usuário: {error}"))?;
    if !install.status.success() {
        let stderr = String::from_utf8_lossy(&install.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&install.stdout).trim().to_owned();
        let detail = format!("{stderr} {stdout}").to_lowercase();
        if detail.contains("nothing matches")
            || detail.contains("nada corresponde")
            || detail.contains("no such ref")
            || detail.contains("no matching")
        {
            return Err(format!(
                "O Flathub não oferece a camada MangoHud para o runtime {branch} deste launcher."
            ));
        }
        return Err(if stderr.is_empty() { stdout } else { stderr });
    }
    if !runtime_has_mangohud(&runtime_ref) {
        return Err(
            "A instalação terminou, mas a extensão não aparece no Flatpak do usuário.".into(),
        );
    }
    let log_dir = home.join("mangologs");
    let permission = format!("--filesystem={}:rw", log_dir.display());
    let override_result =
        host_flatpak(&["override", "--user", &permission, app_id]).map_err(|error| {
            format!("MangoHud instalado, mas não foi possível liberar a pasta de logs: {error}")
        })?;
    if !override_result.status.success() {
        return Err(format!(
            "MangoHud instalado, mas falhou a permissão de log: {}",
            String::from_utf8_lossy(&override_result.stderr).trim()
        ));
    }
    Ok(format!(
        "MangoHud instalado no escopo do usuário para o runtime {branch}; acesso à pasta de logs configurado. Reinicie o launcher."
    ))
}

fn flatpak_steam_is_listed(output: &str) -> bool {
    output
        .lines()
        .any(|line| line.trim() == "com.valvesoftware.Steam")
}

fn is_steam_flatpak_config(path: &Path) -> bool {
    path.to_string_lossy()
        .contains(".var/app/com.valvesoftware.Steam/")
}

fn steam_game_is_running() -> Result<bool, String> {
    let processes = host_program("ps", &["-eo", "args"])
        .map_err(|error| format!("Não foi possível verificar jogos em execução: {error}"))?;
    if !processes.status.success() {
        return Err("Não foi possível verificar jogos em execução.".into());
    }
    if process_list_has_running_steam_game(&String::from_utf8_lossy(&processes.stdout)) {
        return Ok(true);
    }
    let script = r#"for proc in /proc/[0-9]*; do
        [ -O "$proc" ] && [ -r "$proc/environ" ] || continue
        if tr '\0' '\n' < "$proc/environ" 2>/dev/null | grep -Eq '^(SteamAppId|SteamGameId|STEAM_COMPAT_APP_ID)=[1-9][0-9]*$'; then
            printf 'running\n'; exit 0
        fi
    done"#;
    let environment = host_program("sh", &["-c", script]).map_err(|error| error.to_string())?;
    if !environment.status.success() {
        return Err("Não foi possível verificar as sessões Steam/Proton no host.".into());
    }
    Ok(String::from_utf8_lossy(&environment.stdout)
        .lines()
        .any(|line| line == "running"))
}

fn process_list_has_running_steam_game(processes: &str) -> bool {
    processes.lines().any(|line| {
        let line = line.to_ascii_lowercase();
        line.contains("steamlaunch appid=")
            || line.contains(" -applaunch ")
            || line.contains("pressure-vessel-wrap")
            || line.contains("proton waitforexitandrun")
            || line.contains("/steamapps/common/")
    })
}

/// Gracefully close the selected Steam client before editing its VDF. Steam
/// keeps launch options in memory and can overwrite direct file changes.
pub fn close_steam_for_profile_update(target: &GameTarget) -> Result<(), String> {
    if steam_game_is_running()? {
        return Err(
            "Não fechei a Steam porque há um jogo em execução. Encerre o jogo e tente aplicar novamente.".into(),
        );
    }
    if !steam_is_running_for_target(target)? {
        return Ok(());
    }

    let is_flatpak = target
        .steam_root
        .as_ref()
        .is_some_and(|root| is_steam_flatpak_config(root));
    let shutdown = if is_flatpak {
        host_program("flatpak", &["run", "com.valvesoftware.Steam", "-shutdown"])
    } else {
        shutdown_native_steam()
    };
    let shutdown_error = match shutdown {
        Ok(output) if output.status.success() => None,
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            Some(if stderr.is_empty() {
                format!("o comando de encerramento retornou {}", output.status)
            } else {
                stderr
            })
        }
        Err(error) => Some(error.to_string()),
    };

    // Steam may need a few seconds to flush its configuration and stop its
    // helpers. Poll off the GTK thread; never force-kill the client.
    for _ in 0..80 {
        if !steam_is_running_for_target(target)? {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }

    let detail = shutdown_error
        .map(|error| format!(" Detalhe: {error}."))
        .unwrap_or_default();
    Err(format!(
        "Pedi à Steam para fechar, mas ela continua aberta. Feche-a manualmente e tente novamente.{detail}"
    ))
}

/// DistroShelf exports Steam through distrobox-enter; `steam` then exists only
/// inside the container. Use that exported launcher, without invoking a shell.
fn distrobox_steam_shutdown(exec: &str) -> Option<Vec<String>> {
    let words = shell_tokens(exec)
        .into_iter()
        .map(|(_, _, word)| word)
        .collect::<Vec<_>>();
    let [launcher, option, container, separator, steam, ..] = words.as_slice() else {
        return None;
    };
    if Path::new(launcher).file_name()?.to_str()? != "distrobox-enter"
        || !Path::new(launcher).is_absolute()
        || !["-n", "--name"].contains(&option.as_str())
        || container.is_empty()
        || container.starts_with('-')
        || separator != "--"
        || !["steam", "/usr/bin/steam"].contains(&steam.as_str())
    {
        return None;
    }
    Some(vec![
        launcher.clone(),
        option.clone(),
        container.clone(),
        separator.clone(),
        steam.clone(),
        "-shutdown".into(),
    ])
}

fn shutdown_native_steam() -> std::io::Result<std::process::Output> {
    native_steam_program("steam", &["-shutdown"])
}

pub(super) fn native_steam_program(
    program: &str,
    args: &[&str],
) -> std::io::Result<std::process::Output> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut launchers = Vec::new();
    if let Ok(entries) = fs::read_dir(home.join(".local/share/applications")) {
        for entry in entries.filter_map(Result::ok) {
            if entry
                .path()
                .extension()
                .is_none_or(|extension| extension != "desktop")
            {
                continue;
            }
            let Ok(text) = fs::read_to_string(entry.path()) else {
                continue;
            };
            let mut main_entry = false;
            for line in text.lines().map(str::trim) {
                if line.starts_with('[') {
                    main_entry = line == "[Desktop Entry]";
                }
                if main_entry
                    && let Some(exec) = line.strip_prefix("Exec=")
                    && let Some(command) = distrobox_steam_shutdown(exec)
                {
                    launchers.push(command);
                }
            }
        }
    }
    launchers.sort();
    launchers.dedup();
    // Do not choose an arbitrary container when several Steam exports exist.
    if let [command] = launchers.as_slice() {
        let mut arguments = command[1..4].iter().map(String::as_str).collect::<Vec<_>>();
        arguments.push(program);
        arguments.extend_from_slice(args);
        return host_program(&command[0], &arguments);
    }
    host_program(program, args)
}

fn steam_clients() -> Result<Vec<String>, String> {
    let script = r#"uid=$(id -u)
    for proc in /proc/[0-9]*; do
        [ -r "$proc/comm" ] || continue
        read -r comm < "$proc/comm" || continue
        case "$comm" in steam|steamwebhelper) ;; *) continue ;; esac
        [ "$(stat -c %u "$proc" 2>/dev/null)" = "$uid" ] || continue
        if [ ! -r "$proc/environ" ]; then printf 'unknown\n'; continue; fi
        if tr '\0' '\n' < "$proc/environ" 2>/dev/null | grep -qx 'FLATPAK_ID=com.valvesoftware.Steam'; then
            printf 'flatpak\n'
        else
            printf 'native\n'
        fi
    done"#;
    let output = host_program("sh", &["-c", script]).map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("Não foi possível verificar as instalações Steam em execução.".into());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect())
}

fn steam_is_running_for_target(target: &GameTarget) -> Result<bool, String> {
    let clients = steam_clients()?;
    let Some(root) = &target.steam_root else {
        return Ok(!clients.is_empty());
    };
    let kind = if is_steam_flatpak_config(root) {
        "flatpak"
    } else {
        "native"
    };
    Ok(clients
        .iter()
        .any(|client| client == kind || client == "unknown"))
}

/// Enumerates distinct installed Steam roots; aliases of one installation are deduplicated.
pub fn steam_installations(home: &Path) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut candidates = vec![
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        home.join(".var/app/com.valvesoftware.Steam/.steam/steam"),
        home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
        // Snap's per-user Steam data directory.
        home.join("snap/steam/common/.local/share/Steam"),
        home.join("snap/steam/common/.steam/steam"),
    ];
    // Flatpak rewrites XDG_CONFIG_HOME and can also rewrite XDG_DATA_HOME.
    // Reading these values from this process can therefore discover the
    // Adrenalina sandbox instead of the host's Steam installation. Query the
    // host when sandboxed so custom XDG_DATA_HOME/STEAM_DIR installs remain
    // associated with the correct Steam client.
    for env_key in [
        "STEAM_DIR",
        "STEAM_COMPAT_CLIENT_INSTALL_PATH",
        "XDG_DATA_HOME",
    ] {
        let value = host_environment_value(env_key);
        let Some(value) = value else { continue };
        let path = PathBuf::from(value.trim());
        if !path.is_absolute() {
            continue;
        }
        if env_key == "XDG_DATA_HOME" {
            candidates.push(path.join("Steam"));
        } else {
            candidates.push(path);
        }
    }
    candidates
        .into_iter()
        .filter(|root| {
            root.join("config/config.vdf").is_file()
                || root.join("userdata").is_dir()
                || root.join("steamapps").is_dir()
        })
        .filter(|root| seen.insert(root.canonicalize().unwrap_or_else(|_| root.clone())))
        .collect()
}

fn host_environment_value(key: &str) -> Option<String> {
    if std::env::var_os("FLATPAK_ID").is_none() {
        return std::env::var(key).ok();
    }
    host_program("printenv", &[key])
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|value| !value.is_empty())
}

pub fn steam_root_for_target(home: &Path, target: &GameTarget) -> Result<PathBuf, String> {
    if let Some(root) = &target.steam_root {
        return Ok(root.clone());
    }
    let roots = steam_installations(home);
    match roots.as_slice() {
        [root] => Ok(root.clone()),
        [] => Err("Não encontrei a instalação Steam deste jogo.".into()),
        _ => Err("Há mais de uma Steam instalada. Abra o jogo pela entrada Steam nativa ou Steam Flatpak na biblioteca do Adrenalina.".into()),
    }
}

/// Library paths remain associated with the Steam installation that registered them.
pub fn steam_library_paths(steam: &Path) -> Vec<PathBuf> {
    let mut libraries = vec![steam.to_owned()];
    for relative in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
        let Ok(text) = fs::read_to_string(steam.join(relative)) else {
            continue;
        };
        let Ok(mut root) = parse_vdf(&text) else {
            continue;
        };
        let Some(folders) = object_at_mut(&mut root, &["libraryfolders"]) else {
            continue;
        };
        for (key, value) in folders {
            match value {
                VdfValue::Object(fields) => {
                    if let Some((_, VdfValue::Scalar(path))) =
                        fields.iter().find(|(name, _)| name == "path")
                    {
                        libraries.push(PathBuf::from(path.as_str()));
                    }
                }
                VdfValue::Scalar(path) if key.bytes().all(|byte| byte.is_ascii_digit()) => {
                    libraries.push(PathBuf::from(path.as_str()))
                }
                _ => {}
            }
        }
    }
    libraries.sort();
    libraries.dedup();
    libraries
}

fn target_steam_config_paths(home: &Path, target: &GameTarget) -> Result<Vec<PathBuf>, String> {
    let root = steam_root_for_target(home, target)?;
    if target.steam_shortcut {
        let user = target
            .steam_shortcut_user
            .as_deref()
            .filter(|user| !user.is_empty() && user.bytes().all(|b| b.is_ascii_digit()))
            .ok_or("Conta Steam do atalho inválida")?;
        return Ok(vec![
            root.join("userdata")
                .join(user)
                .join("config/shortcuts.vdf"),
        ]);
    }
    let users = fs::read_dir(root.join("userdata"))
        .map_err(|error| format!("{}: {error}", root.join("userdata").display()))?;
    let mut paths = users
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("config/localconfig.vdf"))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    paths.sort();
    Ok(paths)
}

fn load_steam_launch_config(
    path: &Path,
    target: &GameTarget,
) -> Result<(VdfValue, Option<Vec<u8>>), String> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if target.steam_shortcut {
        let id = target.steam_app_id.as_deref().ok_or("AppID ausente")?;
        let options = super::steam_shortcuts::launch_options(
            &bytes,
            id.parse().map_err(|_| "AppID do atalho inválido")?,
        )?;
        let mut root = VdfValue::Object(Vec::new());
        let apps = ensure_object_at_mut(
            &mut root,
            &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"],
        )?;
        let entry = ensure_child_object(apps, id)?;
        set_vdf_scalar(entry, "LaunchOptions", &options);
        Ok((root, Some(bytes)))
    } else {
        let text = std::str::from_utf8(&bytes).map_err(|error| error.to_string())?;
        Ok((parse_vdf(text)?, None))
    }
}

fn save_steam_launch_config(
    path: &Path,
    target: &GameTarget,
    root: &VdfValue,
    original: Option<&[u8]>,
    options: &str,
) -> Result<(), String> {
    if let Some(original) = original {
        if fs::read(path).map_err(|error| error.to_string())? != original {
            return Err("A Steam modificou os atalhos durante a edição; tente novamente com a Steam fechada.".into());
        }
        let id = target
            .steam_app_id
            .as_deref()
            .ok_or("AppID ausente")?
            .parse()
            .map_err(|_| "AppID inválido")?;
        let updated = super::steam_shortcuts::update_launch_options(original, id, options)?;
        atomic_write(path, &updated)
    } else {
        atomic_write(path, serialize_vdf(root).as_bytes())
    }
}

/// Returns the per-game compatibility override from the selected Steam installation.
pub fn selected_steam_compat_tool(
    home: &Path,
    target: &GameTarget,
) -> Result<Option<String>, String> {
    let app_id = target
        .steam_app_id
        .as_deref()
        .ok_or("Este jogo não pertence à Steam.")?;
    if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Identificador Steam inválido.".into());
    }
    let path = steam_root_for_target(home, target)?.join("config/config.vdf");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let mut config = parse_vdf(&text)?;
    let Some(mapping) = object_at_mut(
        &mut config,
        &[
            "InstallConfigStore",
            "Software",
            "Valve",
            "Steam",
            "CompatToolMapping",
        ],
    ) else {
        return Ok(None);
    };
    let Some((_, VdfValue::Object(fields))) = mapping.iter().find(|(key, _)| key == app_id) else {
        return Ok(None);
    };
    Ok(fields
        .iter()
        .find_map(|(key, value)| match (key.as_str(), value) {
            ("name", VdfValue::Scalar(value)) if !value.trim().is_empty() => Some(value.clone()),
            _ => None,
        }))
}

/// Selects an installed compatibility tool for one Steam game, preserving
/// other mappings and keeping a recoverable copy of Steam's config.vdf.
pub fn select_steam_compat_tool(
    home: &Path,
    target: &GameTarget,
    tool_id: &str,
) -> Result<(), String> {
    let app_id = target
        .steam_app_id
        .as_deref()
        .ok_or("Este jogo não pertence à Steam.")?;
    if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Identificador Steam inválido.".into());
    }
    if tool_id.is_empty()
        || tool_id.contains('/')
        || tool_id.contains('\\')
        || tool_id.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err("Identificador Proton inválido.".into());
    }
    if steam_is_running_for_target(target)? {
        return Err("Feche a Steam completamente para salvar a ferramenta selecionada.".into());
    }
    if steam_game_is_running()? {
        return Err("Feche o jogo antes de trocar sua ferramenta Proton.".into());
    }

    let path = steam_root_for_target(home, target)?.join("config/config.vdf");
    let text = fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let updated = merge_steam_compat_tool(&text, app_id, tool_id)?;

    let backup_dir = data_dir(home).join(format!("proton-selection-{}", timestamp()));
    let mut backups = Vec::new();
    save_backup(&path, &backup_dir, &mut backups)?;
    atomic_write(&path, updated.as_bytes())?;
    let persisted =
        fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut persisted_root = parse_vdf(&persisted)?;
    let selected = object_at_mut(
        &mut persisted_root,
        &[
            "InstallConfigStore",
            "Software",
            "Valve",
            "Steam",
            "CompatToolMapping",
            app_id,
        ],
    )
    .and_then(|entry| {
        entry
            .iter()
            .find_map(|(key, value)| match (key.as_str(), value) {
                ("name", VdfValue::Scalar(value)) => Some(value.as_str()),
                _ => None,
            })
    });
    if selected != Some(tool_id) {
        return Err("A Steam não manteve a seleção do Proton no config.vdf.".into());
    }
    write_undo_manifest(&backup_dir, &backups)?;
    Ok(())
}

fn merge_steam_compat_tool(text: &str, app_id: &str, tool_id: &str) -> Result<String, String> {
    let mut root = parse_vdf(text)?;
    let steam = ensure_object_at_mut(
        &mut root,
        &["InstallConfigStore", "Software", "Valve", "Steam"],
    )?;
    let mapping = ensure_child_object(steam, "CompatToolMapping")?;
    let entry = ensure_child_object(mapping, app_id)?;
    set_vdf_scalar(entry, "name", tool_id);
    set_vdf_scalar(entry, "config", "");
    set_vdf_scalar(entry, "priority", "250");

    Ok(serialize_vdf(&root))
}

fn ensure_object_at_mut<'a>(
    mut value: &'a mut VdfValue,
    path: &[&str],
) -> Result<&'a mut Vec<(String, VdfValue)>, String> {
    for component in path {
        let VdfValue::Object(fields) = value else {
            return Err(format!("Estrutura Steam inválida antes de {component}."));
        };
        let index = if let Some(index) = fields.iter().position(|(key, _)| key == component) {
            index
        } else {
            fields.push(((*component).to_owned(), VdfValue::Object(Vec::new())));
            fields.len() - 1
        };
        value = &mut fields[index].1;
    }
    match value {
        VdfValue::Object(fields) => Ok(fields),
        VdfValue::Scalar(_) => {
            Err("A estrutura de compatibilidade da Steam não é um objeto.".into())
        }
    }
}

fn ensure_child_object<'a>(
    fields: &'a mut Vec<(String, VdfValue)>,
    name: &str,
) -> Result<&'a mut Vec<(String, VdfValue)>, String> {
    let index = if let Some(index) = fields.iter().position(|(key, _)| key == name) {
        index
    } else {
        fields.push((name.to_owned(), VdfValue::Object(Vec::new())));
        fields.len() - 1
    };
    match &mut fields[index].1 {
        VdfValue::Object(fields) => Ok(fields),
        VdfValue::Scalar(_) => Err(format!("A entrada Steam {name} está em formato inválido.")),
    }
}

fn set_vdf_scalar(fields: &mut Vec<(String, VdfValue)>, name: &str, value: &str) {
    if let Some((_, existing)) = fields.iter_mut().find(|(key, _)| key == name) {
        *existing = VdfValue::Scalar(value.to_owned());
    } else {
        fields.push((name.to_owned(), VdfValue::Scalar(value.to_owned())));
    }
}

/// Reads the internal compatibility-tool identifier from its manifest.
pub fn parse_vdf_for_tool(text: &str) -> Result<String, String> {
    let mut root = parse_vdf(text)?;
    object_at_mut(&mut root, &["compatibilitytools", "compat_tools"])
        .and_then(|tools| tools.first().map(|(name, _)| name.clone()))
        .ok_or_else(|| "O compatibilitytool.vdf não declara uma ferramenta.".into())
}

fn save_backup(
    path: &Path,
    backup_dir: &Path,
    records: &mut Vec<BackupRecord>,
) -> Result<(), String> {
    if records.iter().any(|record| record.destination == path) {
        return Ok(());
    }
    fs::create_dir_all(backup_dir).map_err(|error| format!("{}: {error}", backup_dir.display()))?;
    let backup = if path.exists() {
        let name = format!(
            "{}.{}",
            records.len(),
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        let destination = backup_dir.join(name);
        fs::copy(path, &destination).map_err(|error| format!("{}: {error}", path.display()))?;
        Some(destination)
    } else {
        None
    };
    records.push(BackupRecord {
        destination: path.to_owned(),
        backup,
    });
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("destination has no parent directory")?;
    fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let temp = parent.join(format!(".ember-mangohud-{}.tmp", std::process::id()));
    fs::write(&temp, bytes).map_err(|error| format!("{}: {error}", temp.display()))?;
    fs::rename(&temp, path).map_err(|error| {
        let _ = fs::remove_file(&temp);
        format!("{}: {error}", path.display())
    })
}

/// Applies per-game environment preferences in the launch configuration owned by
/// Steam and/or Heroic. Existing Steam launch arguments and Heroic environment
/// entries are retained. The caller runs this on a worker thread.
pub fn apply_game_launch_preferences(
    home: &Path,
    target: &GameTarget,
    vars: &[(String, String)],
    gamescope_change: Option<Option<super::gamescope_setup::GamescopeProfile>>,
) -> Result<String, String> {
    let mut target_log_dir = home.join("mangologs");
    if let Some(app_id) = &target.steam_app_id {
        let root = steam_root_for_target(home, target)?;
        let origin = if is_steam_flatpak_config(&root) {
            "flatpak"
        } else {
            "native"
        };
        target_log_dir.push(format!("steam-{origin}-{app_id}"));
    }
    let preferences = vars.iter().cloned().collect();
    let mut optiscaler = super::optiscaler::OptiScalerSettings::from_preferences(&preferences);
    if optiscaler.enabled {
        optiscaler.runtime = read_optiscaler_runtime(home, target);
        optiscaler.validate()?;
    }
    let mut effective_vars = vars.to_vec();
    if optiscaler.enabled {
        for (key, value) in optiscaler.environment().into_iter().filter(|(key, _)| {
            matches!(
                key.as_str(),
                "PROTON_FFX4_UPGRADE" | "PROTON_OPTISCALER_CONFIG"
            )
        }) {
            effective_vars.retain(|(existing, _)| existing != &key);
            effective_vars.push((key, value));
        }
    }
    let vars = effective_vars.as_slice();
    if vars
        .iter()
        .any(|(key, value)| key == "MANGOHUD" && value == "1")
    {
        ensure_shared_mangohud_log_dir(&home.join("mangologs"))?;
        fs::create_dir_all(&target_log_dir)
            .map_err(|error| format!("{}: {error}", target_log_dir.display()))?;
    }
    let gamescope_change = gamescope_change
        .map(|profile| {
            profile
                .map(super::gamescope_setup::GamescopeProfile::validate)
                .transpose()
        })
        .transpose()?;
    let mut changed = 0usize;
    let mut vkbasalt_ready = false;
    let mut vkbasalt_host_elf32_available = None;
    let mut vkbasalt_sharpness_applied = None;
    let mut vkbasalt_antialiasing_applied = None;
    let mut vkbasalt_logs = Vec::new();
    if let Some(app_id) = target.steam_app_id.as_deref() {
        if !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("appid Steam inválido".into());
        }
        if steam_is_running_for_target(target)? {
            return Err(
                "A Steam ainda está aberta. Feche-a completamente (inclusive pela bandeja) e aplique novamente; enquanto ela está aberta, pode sobrescrever as opções do jogo sem salvar a resolução.".into(),
            );
        }
        let configs = target_steam_config_paths(home, target)?;
        let backup_dir = data_dir(home).join(format!("game-profiles-{}", timestamp()));
        let mut backups = Vec::new();
        let mut found = false;
        let mut profile_usage = std::collections::BTreeMap::new();
        for path in configs {
            let (mut root, shortcut_bytes) = load_steam_launch_config(&path, target)?;
            let apps = object_at_mut(
                &mut root,
                &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"],
            )
            .ok_or_else(|| format!("Estrutura Steam apps ausente em {}", path.display()))?;
            let Some((_, VdfValue::Object(fields))) =
                apps.iter_mut().find(|(key, _)| key == app_id)
            else {
                continue;
            };
            let flatpak = is_steam_flatpak_config(&path);
            let mut game_profile_changed = false;
            let mut game_vars = vars.to_vec();
            let sharpness = requested_vkbasalt_sharpness(&game_vars)?;
            let cas_enabled = game_vars
                .iter()
                .any(|(key, _)| key == "VKBASALT_CAS_SHARPNESS");
            let antialiasing = requested_vkbasalt_antialiasing(&game_vars)?;
            let reshade_effects = requested_vkbasalt_effects(&game_vars)?;
            game_vars.retain(|(key, _)| {
                key != "VKBASALT_CAS_SHARPNESS"
                    && key != "EMBERGPU_VKBASALT_AA"
                    && key != "EMBERGPU_VKBASALT_EFFECTS"
            });
            if flatpak
                && game_vars.iter().any(|(key, value)| {
                    (key == "MANGOHUD" || key == "ENABLE_VKBASALT") && value == "1"
                })
            {
                if game_vars
                    .iter()
                    .any(|(key, value)| key == "MANGOHUD" && value == "1")
                {
                    ensure_bundled_mangohud(home, "com.valvesoftware.Steam", true)?;
                }
                install_steam_flatpak_wrapper(home, &backup_dir, &mut backups)?;
                if !backups.is_empty() {
                    write_undo_manifest(&backup_dir, &backups)?;
                }
            } else if game_vars
                .iter()
                .any(|(key, value)| key == "MANGOHUD" && value == "1")
                && !native_steam_program("sh", &["-c", "command -v mangohud >/dev/null"])
                    .is_ok_and(|output| output.status.success())
            {
                return Err("MangoHud não está instalado no sistema para a Steam nativa.".into());
            }
            if vars
                .iter()
                .any(|(key, value)| key == "ENABLE_VKBASALT" && value == "1")
            {
                match ensure_bundled_vkbasalt(home, "com.valvesoftware.Steam", flatpak) {
                    Ok(runtime) => {
                        if !flatpak {
                            vkbasalt_host_elf32_available = Some(steam_vkbasalt_architectures()?.1);
                        }
                        let config = write_game_vkbasalt_config(
                            home,
                            "com.valvesoftware.Steam",
                            app_id,
                            flatpak,
                            &runtime,
                            cas_enabled,
                            antialiasing.as_deref(),
                            &reshade_effects,
                            sharpness,
                        )?;
                        if cas_enabled {
                            vkbasalt_sharpness_applied = Some(sharpness);
                        }
                        vkbasalt_antialiasing_applied = antialiasing.clone();
                        game_vars.retain(|(key, _)| key != "VKBASALT_CONFIG_FILE");
                        let log = Path::new(&config).with_extension("log");
                        game_vars.push(("VKBASALT_CONFIG_FILE".into(), config));
                        game_vars.retain(|(key, _)| key != "VK_ADD_IMPLICIT_LAYER_PATH");
                        if flatpak && runtime.join("share/vulkan/implicit_layer.d").is_dir() {
                            game_vars.push((
                                "VK_ADD_IMPLICIT_LAYER_PATH".into(),
                                runtime
                                    .join("share/vulkan/implicit_layer.d")
                                    .display()
                                    .to_string(),
                            ));
                        }
                        game_vars.retain(|(key, _)| key != "VKBASALT_LOG_FILE");
                        game_vars.push(("VKBASALT_LOG_FILE".into(), log.display().to_string()));
                        game_vars.retain(|(key, _)| key != "VKBASALT_LOG_LEVEL");
                        game_vars.push(("VKBASALT_LOG_LEVEL".into(), "info".into()));
                        vkbasalt_logs.push(log.display().to_string());
                        vkbasalt_ready = true;
                    }
                    Err(error) => return Err(error),
                }
            }
            ensure_mangohud_logging(&mut game_vars, &target_log_dir);
            if game_vars
                .iter()
                .any(|(key, value)| key == "MANGOHUD" && value == "1")
            {
                game_profile_changed = write_steam_mangohud_profile(
                    home,
                    flatpak,
                    &target.title,
                    app_id,
                    &mut game_vars,
                    &backup_dir,
                    &mut backups,
                )?;
                if !backups.is_empty() {
                    write_undo_manifest(&backup_dir, &backups)?;
                }
            } else {
                game_vars.retain(|(key, _)| key != "MANGOHUD_CONFIGFILE");
            }
            let stored_launch_options = match fields.iter().find(|(key, _)| key == "LaunchOptions")
            {
                Some((_, VdfValue::Scalar(value))) => value.clone(),
                Some(_) => {
                    return Err(format!(
                        "LaunchOptions Steam inválido em {}",
                        path.display()
                    ));
                }
                None => "%command%".to_owned(),
            };
            let launch_options = read_steam_launch_profile(
                home,
                flatpak,
                &target.title,
                app_id,
                &stored_launch_options,
            )?;
            let merged = merge_environment(&launch_options, &game_vars);
            let merged = if flatpak
                && game_vars.iter().any(|(key, value)| {
                    (key == "MANGOHUD" || key == "ENABLE_VKBASALT") && value == "1"
                }) {
                transform_flatpak_launch_options(&merged)
            } else if game_vars
                .iter()
                .any(|(key, value)| key == "MANGOHUD" && value == "1")
            {
                transform_launch_options(&merged)
            } else {
                merged
            };
            let merged = if let Some(profile) = gamescope_change {
                let gamescope_wrapper = if profile.is_some() {
                    Some(super::gamescope_setup::ensure_bundle(
                        home,
                        "com.valvesoftware.Steam",
                        flatpak,
                    )?)
                } else {
                    None
                };
                let transformed = super::gamescope_setup::transform_steam_profile(
                    &merged,
                    profile,
                    gamescope_wrapper.as_deref(),
                )?;
                super::gamescope_setup::transform_steam_game_resolution(
                    &transformed,
                    app_id,
                    profile.map(|profile| profile.resolution),
                )?
            } else {
                merged
            };

            let managed_profile_active = has_adrenalina_launch_settings(&merged);
            let mut profile_file_changed = false;
            let persisted_launch_options = if managed_profile_active {
                profile_file_changed = write_steam_launch_profile(
                    home,
                    flatpak,
                    &target.title,
                    app_id,
                    &merged,
                    &backup_dir,
                    &mut backups,
                )?;
                steam_launch_profile_pointer(&target.title)
            } else {
                merged.clone()
            };

            let launch_options = match fields.iter_mut().find(|(key, _)| key == "LaunchOptions") {
                Some((_, VdfValue::Scalar(value))) => value,
                Some(_) => {
                    return Err(format!(
                        "LaunchOptions Steam inválido em {}",
                        path.display()
                    ));
                }
                None => {
                    fields.push((
                        "LaunchOptions".into(),
                        VdfValue::Scalar(persisted_launch_options.clone()),
                    ));
                    match fields.last_mut().unwrap().1 {
                        VdfValue::Scalar(ref mut value) => value,
                        _ => unreachable!(),
                    }
                }
            };
            if *launch_options != persisted_launch_options {
                *launch_options = persisted_launch_options.clone();
                save_backup(&path, &backup_dir, &mut backups)?;
                save_steam_launch_config(
                    &path,
                    target,
                    &root,
                    shortcut_bytes.as_deref(),
                    &persisted_launch_options,
                )?;
                let (mut persisted_root, _) = load_steam_launch_config(&path, target)?;
                let persisted_options = object_at_mut(
                    &mut persisted_root,
                    &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"],
                )
                .and_then(|apps| apps.iter().find(|(key, _)| key == app_id))
                .and_then(|(_, app)| match app {
                    VdfValue::Object(fields) => {
                        fields.iter().find(|(key, _)| key == "LaunchOptions")
                    }
                    VdfValue::Scalar(_) => None,
                })
                .and_then(|(_, value)| match value {
                    VdfValue::Scalar(value) => Some(value.as_str()),
                    VdfValue::Object(_) => None,
                });
                if persisted_options != Some(persisted_launch_options.as_str()) {
                    return Err(format!(
                        "Steam substituiu as opções de lançamento de {app_id} durante a gravação. Feche a Steam e tente aplicar novamente."
                    ));
                }
                changed += 1;
            } else if game_profile_changed || profile_file_changed {
                changed += 1;
            }
            profile_usage
                .entry(flatpak)
                .and_modify(|active| *active |= managed_profile_active)
                .or_insert(managed_profile_active);
            found = true;
        }
        // A profile can be shared by several Steam accounts. Keep it available
        // until all of their launch options have been saved and verified.
        for (flatpak, _) in profile_usage.into_iter().filter(|(_, active)| !active) {
            remove_steam_launch_profile(
                home,
                flatpak,
                &target.title,
                app_id,
                &backup_dir,
                &mut backups,
            )?;
        }
        if !backups.is_empty() {
            write_undo_manifest(&backup_dir, &backups)?;
        }
        if !found && target.heroic_id.is_none() {
            return Err(format!(
                "O jogo Steam {app_id} não foi encontrado em localconfig.vdf."
            ));
        }
    }
    if let Some(id) = target.heroic_id.as_deref() {
        if id.is_empty()
            || !id
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
            || id == "."
            || id == ".."
        {
            return Err("identificador Heroic inválido".into());
        }
        let candidates = [
            home.join(format!(
                ".var/app/com.heroicgameslauncher.hgl/config/heroic/GamesConfig/{id}.json"
            )),
            home.join(format!(".config/heroic/GamesConfig/{id}.json")),
        ];
        let path = candidates
            .into_iter()
            .find(|path| path.is_file())
            .ok_or_else(|| format!("Configuração Heroic não encontrada para {id}."))?;
        let flatpak = path
            .to_string_lossy()
            .contains(".var/app/com.heroicgameslauncher.hgl/");
        let mut game_vars = vars.to_vec();
        let sharpness = requested_vkbasalt_sharpness(&game_vars)?;
        let cas_enabled = game_vars
            .iter()
            .any(|(key, _)| key == "VKBASALT_CAS_SHARPNESS");
        let antialiasing = requested_vkbasalt_antialiasing(&game_vars)?;
        let reshade_effects = requested_vkbasalt_effects(&game_vars)?;
        game_vars.retain(|(key, _)| {
            key != "VKBASALT_CAS_SHARPNESS"
                && key != "EMBERGPU_VKBASALT_AA"
                && key != "EMBERGPU_VKBASALT_EFFECTS"
        });
        let enable_mangohud = game_vars
            .iter()
            .any(|(key, value)| key == "MANGOHUD" && value == "1");
        if enable_mangohud {
            ensure_bundled_mangohud(home, "com.heroicgameslauncher.hgl", flatpak)?;
        }
        if vars
            .iter()
            .any(|(key, value)| key == "ENABLE_VKBASALT" && value == "1")
        {
            match ensure_bundled_vkbasalt(home, "com.heroicgameslauncher.hgl", flatpak) {
                Ok(runtime) => {
                    if !flatpak {
                        vkbasalt_host_elf32_available = Some(host_vkbasalt_architectures()?.1);
                    }
                    let config = write_game_vkbasalt_config(
                        home,
                        "com.heroicgameslauncher.hgl",
                        id,
                        flatpak,
                        &runtime,
                        cas_enabled,
                        antialiasing.as_deref(),
                        &reshade_effects,
                        sharpness,
                    )?;
                    if cas_enabled {
                        vkbasalt_sharpness_applied = Some(sharpness);
                    }
                    vkbasalt_antialiasing_applied = antialiasing.clone();
                    game_vars.retain(|(key, _)| key != "VKBASALT_CONFIG_FILE");
                    let log = Path::new(&config).with_extension("log");
                    game_vars.push(("VKBASALT_CONFIG_FILE".into(), config));
                    game_vars.retain(|(key, _)| key != "VK_ADD_IMPLICIT_LAYER_PATH");
                    if flatpak && runtime.join("share/vulkan/implicit_layer.d").is_dir() {
                        game_vars.push((
                            "VK_ADD_IMPLICIT_LAYER_PATH".into(),
                            runtime
                                .join("share/vulkan/implicit_layer.d")
                                .display()
                                .to_string(),
                        ));
                    }
                    game_vars.retain(|(key, _)| key != "VKBASALT_LOG_FILE");
                    game_vars.push(("VKBASALT_LOG_FILE".into(), log.display().to_string()));
                    game_vars.retain(|(key, _)| key != "VKBASALT_LOG_LEVEL");
                    game_vars.push(("VKBASALT_LOG_LEVEL".into(), "info".into()));
                    vkbasalt_logs.push(log.display().to_string());
                    vkbasalt_ready = true;
                }
                Err(error) => return Err(error),
            }
        }
        ensure_mangohud_logging(&mut game_vars, &target_log_dir);
        let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let mut value: Value = serde_json::from_slice(&bytes)
            .map_err(|error| format!("JSON Heroic inválido: {error}"))?;
        let settings = value
            .get_mut(id)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| "Objeto de jogo Heroic ausente.".to_owned())?;
        if let Some(profile) = gamescope_change {
            let gamescope_wrapper = if profile.is_some() {
                Some(super::gamescope_setup::ensure_bundle(
                    home,
                    "com.heroicgameslauncher.hgl",
                    flatpak,
                )?)
            } else {
                None
            };
            super::gamescope_setup::update_heroic_profile(
                settings,
                profile,
                gamescope_wrapper.as_deref(),
            )?;
        }
        if enable_mangohud {
            settings.insert("showMangohud".into(), Value::Bool(true));
        }
        let env = settings
            .entry("enviromentOptions")
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or_else(|| "enviromentOptions Heroic não é uma lista.".to_owned())?;
        let managed = [
            "MANGOHUD",
            "MANGOHUD_CONFIG",
            "MANGOHUD_CONFIGFILE",
            "ENABLE_VKBASALT",
            "VKBASALT_CONFIG_FILE",
            "VKBASALT_LOG_FILE",
            "VKBASALT_LOG_LEVEL",
            "VK_ADD_IMPLICIT_LAYER_PATH",
            "EMBERGPU_VKBASALT_AA",
            "EMBERGPU_VKBASALT_EFFECTS",
            "MESA_VK_WSI_PRESENT_MODE",
            "ENABLE_LAYER_MESA_ANTI_LAG",
            "PROTON_USE_OPTISCALER",
            "PROTON_OPTISCALER_CONFIG",
            "PROTON_OPTISCALER_NAME",
            "PROTON_FSR4_UPGRADE",
            "PROTON_FFX4_UPGRADE",
            "DXIL_SPIRV_CONFIG",
        ];
        env.retain(|entry| {
            entry
                .get("key")
                .and_then(Value::as_str)
                .is_none_or(|key| !managed.contains(&key))
        });
        for (key, value) in &game_vars {
            if !value.is_empty() {
                env.push(serde_json::json!({"key": key, "value": value}));
            }
        }
        let output = serde_json::to_vec_pretty(&value).map_err(|error| error.to_string())?;
        if bytes != output {
            let backup_dir = data_dir(home).join(format!("game-profiles-{}", timestamp()));
            let mut backups = Vec::new();
            save_backup(&path, &backup_dir, &mut backups)?;
            atomic_write(&path, &output)?;
            write_undo_manifest(&backup_dir, &backups)?;
            changed += 1;
        }
    }
    let message = if changed == 0 && !vkbasalt_ready {
        "Preferências já estavam aplicadas no launcher.".to_owned()
    } else {
        let vk_note = if vkbasalt_ready {
            let arch_note = if vkbasalt_host_elf32_available == Some(false) {
                " Atenção: o host não tem a biblioteca vkBasalt de 32 bits; jogos 32-bit não terão o efeito."
            } else {
                ""
            };
            let mut enabled = Vec::new();
            if let Some(sharpness) = vkbasalt_sharpness_applied {
                enabled.push(format!("CAS {:.2}", sharpness));
            }
            if let Some(antialiasing) = vkbasalt_antialiasing_applied {
                enabled.push(format!("{} antisserrilhado", antialiasing.to_uppercase()));
            }
            format!(
                " vkBasalt {} configurado; reinicie o jogo.{arch_note} Log para confirmar carregamento: {}",
                enabled.join(" + "),
                vkbasalt_logs.join(", ")
            )
        } else {
            String::new()
        };
        format!(
            "Preferências aplicadas em {changed} configuração(ões). Cópia de segurança criada; reinicie o launcher se já estava aberto.{vk_note}"
        )
    };
    Ok(message)
}

fn write_game_vkbasalt_config(
    home: &Path,
    app_id: &str,
    game_id: &str,
    flatpak: bool,
    runtime: &Path,
    cas_enabled: bool,
    antialiasing: Option<&str>,
    reshade_effects: &[String],
    sharpness: f64,
) -> Result<String, String> {
    let safe_id: String = game_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let directory = if flatpak {
        home.join(format!(".var/app/{app_id}/config/vkBasalt/embergpu"))
    } else {
        home.join(".config/vkBasalt/embergpu")
    };
    let path = directory.join(format!("{safe_id}.conf"));
    let mut effects = Vec::new();
    if let Some(mode) = antialiasing {
        match mode {
            "smaa" | "fxaa" => effects.push(mode.to_owned()),
            _ => return Err("tipo de antisserrilhado inválido.".into()),
        }
    }
    if cas_enabled {
        effects.push("cas".into());
    }
    let shader_dir = runtime.join("share/reshade-shaders/Shaders");
    let texture_dir = runtime.join("share/reshade-shaders/Textures");
    let mut custom_effect_config = String::new();
    for selected in reshade_effects {
        let effect = VK_BASALT_RESHADE_EFFECTS
            .iter()
            .find(|effect| effect.name == selected)
            .ok_or_else(|| format!("efeito vkBasalt desconhecido: {selected}"))?;
        let shader = shader_dir.join(effect.file);
        if !shader.is_file() {
            return Err(format!(
                "shader {} não foi encontrado no pacote do Adrenalina.",
                effect.file
            ));
        }
        let effect_id = format!("embergpu_{}", effect.name);
        effects.push(effect_id.clone());
        custom_effect_config.push_str(&format!("{} = \"{}\"\n", effect_id, shader.display()));
    }
    if effects.is_empty() {
        return Err("vkBasalt precisa de pelo menos um efeito ativo.".into());
    }
    let mut content = format!(
        "# Gerenciado pelo Adrenalina para este jogo.\neffects = {}\ntoggleKey = Home\nenableOnLaunch = True\ncasSharpness = {sharpness:.2}\n",
        effects.join(":"),
    );
    if !reshade_effects.is_empty() {
        content.push_str(&format!(
            "reshadeIncludePath = \"{}\"\nreshadeTexturePath = \"{}\"\n{}",
            shader_dir.display(),
            texture_dir.display(),
            custom_effect_config,
        ));
    }
    let existing = fs::read_to_string(&path).ok();
    if let Some(existing) = existing.as_deref() {
        const OLD_DEFAULT: &str = "effects = cas\nenableOnLaunch = True\ncasSharpness = 0.4\n";
        let is_managed = existing.starts_with("# Gerenciado pelo Adrenalina para este jogo.")
            || existing.starts_with("# Gerenciado pelo EmberGPU para este jogo.");
        if !is_managed && existing != OLD_DEFAULT {
            return Err(format!(
                "{} já existe e não pertence ao Adrenalina; não foi sobrescrito.",
                path.display()
            ));
        }
        if existing == content {
            return Ok(path.display().to_string());
        }
    }
    {
        let backup_dir = data_dir(home).join(format!("game-profiles-{}", timestamp()));
        let mut backups = Vec::new();
        save_backup(&path, &backup_dir, &mut backups)?;
        atomic_write(&path, content.as_bytes())?;
        write_undo_manifest(&backup_dir, &backups)?;
    }
    Ok(path.display().to_string())
}

fn requested_vkbasalt_sharpness(vars: &[(String, String)]) -> Result<f64, String> {
    let Some((_, value)) = vars.iter().find(|(key, _)| key == "VKBASALT_CAS_SHARPNESS") else {
        return Ok(0.4);
    };
    let sharpness = value
        .parse::<f64>()
        .map_err(|_| "intensidade CAS inválida; use um valor entre 0 e 1".to_owned())?;
    if !sharpness.is_finite() || !(0.0..=1.0).contains(&sharpness) {
        return Err("intensidade CAS fora do intervalo; use um valor entre 0 e 1".into());
    }
    Ok(sharpness)
}

pub fn read_game_launch_preferences(
    home: &Path,
    target: &GameTarget,
) -> Result<HashMap<String, String>, String> {
    let mut preferences = HashMap::new();
    if let Some(app_id) = target.steam_app_id.as_deref() {
        for path in target_steam_config_paths(home, target)? {
            let Ok((mut root, _)) = load_steam_launch_config(&path, target) else {
                continue;
            };
            let Some(apps) = object_at_mut(
                &mut root,
                &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"],
            ) else {
                continue;
            };
            let Some((_, VdfValue::Object(fields))) =
                apps.iter_mut().find(|(key, _)| key == app_id)
            else {
                continue;
            };
            let Some((_, VdfValue::Scalar(stored_options))) =
                fields.iter().find(|(key, _)| key == "LaunchOptions")
            else {
                continue;
            };
            let options = read_steam_launch_profile(
                home,
                is_steam_flatpak_config(&path),
                &target.title,
                app_id,
                stored_options,
            )?;
            for (_, _, word) in shell_tokens(&options) {
                if let Some((key, value)) = word.split_once('=') {
                    if [
                        "MANGOHUD",
                        "MANGOHUD_CONFIG",
                        "ENABLE_VKBASALT",
                        "VKBASALT_CONFIG_FILE",
                        "VKBASALT_LOG_FILE",
                        "VKBASALT_LOG_LEVEL",
                        "EMBERGPU_VKBASALT_EFFECTS",
                        "VK_ADD_IMPLICIT_LAYER_PATH",
                        "MESA_VK_WSI_PRESENT_MODE",
                        "ENABLE_LAYER_MESA_ANTI_LAG",
                        "PROTON_USE_OPTISCALER",
                        "PROTON_OPTISCALER_CONFIG",
                        "PROTON_OPTISCALER_NAME",
                        "PROTON_FSR4_UPGRADE",
                        "PROTON_FFX4_UPGRADE",
                        "DXIL_SPIRV_CONFIG",
                    ]
                    .contains(&key)
                    {
                        preferences.insert(key.to_owned(), value.to_owned());
                    }
                }
            }
            if let Some(profile) = super::gamescope_setup::read_steam_profile(&options) {
                preferences.insert("EMBERGPU_GAMESCOPE".into(), profile.resolution.encode());
                preferences.insert("EMBERGPU_GAMESCOPE_PROFILE".into(), profile.encode());
            }
        }
    }
    if let Some(id) = target.heroic_id.as_deref() {
        let path = [
            home.join(format!(
                ".var/app/com.heroicgameslauncher.hgl/config/heroic/GamesConfig/{id}.json"
            )),
            home.join(format!(".config/heroic/GamesConfig/{id}.json")),
        ]
        .into_iter()
        .find(|path| path.is_file());
        if let Some(path) = path {
            let text = fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let value: Value = serde_json::from_str(&text)
                .map_err(|error| format!("JSON Heroic inválido: {error}"))?;
            if let Some(settings) = value.get(id) {
                if let Some(profile) = super::gamescope_setup::read_heroic_profile(settings) {
                    preferences.insert("EMBERGPU_GAMESCOPE".into(), profile.resolution.encode());
                    preferences.insert("EMBERGPU_GAMESCOPE_PROFILE".into(), profile.encode());
                }
            }
            if let Some(options) = value
                .get(id)
                .and_then(|game| game.get("enviromentOptions"))
                .and_then(Value::as_array)
            {
                for option in options {
                    if let (Some(key), Some(value)) = (
                        option.get("key").and_then(Value::as_str),
                        option.get("value").and_then(Value::as_str),
                    ) {
                        if [
                            "MANGOHUD",
                            "MANGOHUD_CONFIG",
                            "ENABLE_VKBASALT",
                            "VKBASALT_CONFIG_FILE",
                            "VKBASALT_LOG_FILE",
                            "VKBASALT_LOG_LEVEL",
                            "EMBERGPU_VKBASALT_EFFECTS",
                            "VK_ADD_IMPLICIT_LAYER_PATH",
                            "MESA_VK_WSI_PRESENT_MODE",
                            "ENABLE_LAYER_MESA_ANTI_LAG",
                            "PROTON_USE_OPTISCALER",
                            "PROTON_OPTISCALER_CONFIG",
                            "PROTON_OPTISCALER_NAME",
                            "PROTON_FSR4_UPGRADE",
                            "PROTON_FFX4_UPGRADE",
                            "DXIL_SPIRV_CONFIG",
                        ]
                        .contains(&key)
                        {
                            preferences.insert(key.to_owned(), value.to_owned());
                        }
                    }
                }
            }
        }
    }
    if preferences
        .get("ENABLE_VKBASALT")
        .is_some_and(|value| value == "1")
    {
        let effects = read_game_vkbasalt_effects(&preferences)?;
        if !effects.is_empty() {
            preferences.insert("EMBERGPU_VKBASALT_EFFECTS".into(), effects.join(","));
        }
    }
    Ok(preferences)
}

pub fn read_game_vkbasalt_sharpness(preferences: &HashMap<String, String>) -> Result<f64, String> {
    let Some(path) = preferences.get("VKBASALT_CONFIG_FILE") else {
        return Ok(0.4);
    };
    match fs::read_to_string(path) {
        Ok(config) => parse_vkbasalt_sharpness(&config),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0.4),
        Err(error) => Err(format!("{path}: {error}")),
    }
}

fn read_game_vkbasalt_config(
    preferences: &HashMap<String, String>,
) -> Result<Option<String>, String> {
    let Some(path) = preferences.get("VKBASALT_CONFIG_FILE") else {
        return Ok(None);
    };
    match fs::read_to_string(path) {
        Ok(config) => Ok(Some(config)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{path}: {error}")),
    }
}

pub fn read_game_vkbasalt_antialiasing(
    preferences: &HashMap<String, String>,
) -> Result<Option<&'static str>, String> {
    let Some(config) = read_game_vkbasalt_config(preferences)? else {
        return Ok(None);
    };
    let effects = parse_vkbasalt_effects(&config);
    Ok(if effects.contains(&"smaa") {
        Some("smaa")
    } else if effects.contains(&"fxaa") {
        Some("fxaa")
    } else {
        None
    })
}

pub fn read_game_vkbasalt_has_cas(preferences: &HashMap<String, String>) -> Result<bool, String> {
    let Some(config) = read_game_vkbasalt_config(preferences)? else {
        return Ok(preferences
            .get("ENABLE_VKBASALT")
            .is_some_and(|value| value == "1"));
    };
    let effects = parse_vkbasalt_effects(&config);
    if effects.is_empty() {
        return Ok(preferences
            .get("ENABLE_VKBASALT")
            .is_some_and(|value| value == "1"));
    }
    Ok(effects.contains(&"cas"))
}

pub fn read_game_vkbasalt_effects(
    preferences: &HashMap<String, String>,
) -> Result<Vec<String>, String> {
    let Some(config) = read_game_vkbasalt_config(preferences)? else {
        return Ok(Vec::new());
    };
    Ok(parse_vkbasalt_effects(&config)
        .into_iter()
        .filter_map(|name| {
            let name = name.strip_prefix("embergpu_")?;
            VK_BASALT_RESHADE_EFFECTS
                .iter()
                .find(|effect| effect.name == name)
                .map(|effect| effect.name.to_owned())
        })
        .collect())
}

fn parse_vkbasalt_effects(config: &str) -> Vec<&str> {
    config
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == "effects")
        .map(|(_, value)| {
            value
                .split(':')
                .map(str::trim)
                .filter(|effect| !effect.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn requested_vkbasalt_antialiasing(vars: &[(String, String)]) -> Result<Option<String>, String> {
    let Some((_, value)) = vars.iter().find(|(key, _)| key == "EMBERGPU_VKBASALT_AA") else {
        return Ok(None);
    };
    match value.as_str() {
        "fxaa" | "smaa" => Ok(Some(value.clone())),
        "off" => Ok(None),
        _ => Err("Antisserrilhado inválido; use fxaa, smaa ou off".into()),
    }
}

fn requested_vkbasalt_effects(vars: &[(String, String)]) -> Result<Vec<String>, String> {
    let Some((_, value)) = vars
        .iter()
        .find(|(key, _)| key == "EMBERGPU_VKBASALT_EFFECTS")
    else {
        return Ok(Vec::new());
    };
    let mut effects = Vec::new();
    for name in value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        if !VK_BASALT_RESHADE_EFFECTS
            .iter()
            .any(|effect| effect.name == name)
        {
            return Err(format!("efeito vkBasalt não reconhecido: {name}"));
        }
        if !effects.iter().any(|effect| effect == name) {
            effects.push(name.to_owned());
        }
    }
    Ok(effects)
}

fn parse_vkbasalt_sharpness(config: &str) -> Result<f64, String> {
    let value = config
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == "casSharpness")
        .map(|(_, value)| value.trim())
        .unwrap_or("0.4");
    let sharpness = value
        .parse::<f64>()
        .map_err(|_| "valor casSharpness inválido no arquivo vkBasalt".to_owned())?;
    if !sharpness.is_finite() || !(0.0..=1.0).contains(&sharpness) {
        return Err("casSharpness precisa estar entre 0 e 1".into());
    }
    Ok(sharpness)
}

fn merge_environment(existing: &str, vars: &[(String, String)]) -> String {
    let managed = [
        "MANGOHUD",
        "MANGOHUD_CONFIG",
        "MANGOHUD_CONFIGFILE",
        "ENABLE_VKBASALT",
        "VKBASALT_CONFIG_FILE",
        "VKBASALT_LOG_FILE",
        "VKBASALT_LOG_LEVEL",
        "VK_ADD_IMPLICIT_LAYER_PATH",
        "EMBERGPU_VKBASALT_AA",
        "EMBERGPU_VKBASALT_EFFECTS",
        "MESA_VK_WSI_PRESENT_MODE",
        "ENABLE_LAYER_MESA_ANTI_LAG",
        "PROTON_USE_OPTISCALER",
        "PROTON_OPTISCALER_CONFIG",
        "PROTON_OPTISCALER_NAME",
        "PROTON_FSR4_UPGRADE",
        "PROTON_FFX4_UPGRADE",
        "DXIL_SPIRV_CONFIG",
        // Resolution is represented by the managed Gamescope wrapper now.
        // Remove this legacy hint whenever applying settings so native mode
        // cannot reload a stale custom resolution from old launch options.
        "EMBERGPU_GAMESCOPE",
        // Full per-game Gamescope options are read from the managed wrapper;
        // this JSON assignment is only a UI hint and must not be duplicated.
        "EMBERGPU_GAMESCOPE_PROFILE",
    ];
    let tokens = shell_tokens(existing);
    let mut output = existing.to_owned();
    for (start, end, word) in tokens.iter().rev() {
        if managed
            .iter()
            .any(|key| word.starts_with(&format!("{key}=")))
        {
            output.replace_range(*start..*end, "");
        }
    }
    let prefix = vars
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| {
            if key == "MANGOHUD_CONFIGFILE"
                && value.starts_with("$XDG_CONFIG_HOME/MangoHud/Adrenalina/")
            {
                format!("{key}=\"{value}\"")
            } else if key == "PROTON_OPTISCALER_CONFIG"
                || value
                    .chars()
                    .any(|ch| !ch.is_ascii_alphanumeric() && !"_./,:=+-".contains(ch))
            {
                // Proton parses this as a semicolon-separated string. Keep it
                // one shell assignment instead of treating each semicolon as
                // a command separator in launch options.
                format!("{key}='{}'", value.replace('\'', "'\\''"))
            } else {
                format!("{key}={value}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if prefix.is_empty() {
        return normalize_launch_option_spacing(&output);
    }
    let leading_whitespace = output.len() - output.trim_start().len();
    output.insert_str(leading_whitespace, &format!("{prefix} "));
    if !shell_tokens(&output)
        .iter()
        .any(|(_, _, word)| word.eq_ignore_ascii_case("%command%"))
    {
        output.push_str(" %command%");
    }
    normalize_launch_option_spacing(&output)
}

pub(super) fn normalize_launch_option_spacing(options: &str) -> String {
    let mut normalized = String::with_capacity(options.len());
    let mut quote = None;
    let mut escaped = false;
    let mut pending_space = false;

    for ch in options.trim().chars() {
        if escaped {
            normalized.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
                pending_space = false;
            }
            normalized.push(ch);
            escaped = true;
            continue;
        }
        if let Some(quote_char) = quote {
            normalized.push(ch);
            if ch == quote_char {
                quote = None;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
                pending_space = false;
            }
            quote = Some(ch);
            normalized.push(ch);
        } else if ch.is_whitespace() {
            pending_space = true;
        } else {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
            }
            pending_space = false;
            normalized.push(ch);
        }
    }
    normalized
}

fn ensure_mangohud_logging(vars: &mut Vec<(String, String)>, log_dir: &Path) {
    if !vars
        .iter()
        .any(|(key, value)| key == "MANGOHUD" && value == "1")
    {
        return;
    }
    let config_index = vars.iter().position(|(key, _)| key == "MANGOHUD_CONFIG");
    let mut options: Vec<String> = config_index
        .map(|index| {
            vars[index]
                .1
                .split(',')
                .map(|option| option.trim().to_owned())
                .filter(|option| !option.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let hide_overlay = options
        .iter()
        .any(|option| option == "no_display" || option == "preset=0");
    options.retain(|option| option != "no_display" && option != "preset=0");
    for (key, value) in [
        ("autostart_log", "autostart_log=1".to_owned()),
        ("log_interval", "log_interval=100".to_owned()),
        (
            "output_folder",
            format!("output_folder={}", log_dir.display()),
        ),
    ] {
        options.retain(|option| option.split('=').next() != Some(key));
        options.push(value);
    }
    for required in ["fps", "frametime"] {
        if !options.iter().any(|option| option == required) {
            options.push(required.to_owned());
        }
    }
    if hide_overlay {
        for (key, value) in [
            ("alpha", "alpha=0"),
            ("background_alpha", "background_alpha=0"),
        ] {
            options.retain(|option| option.split('=').next() != Some(key));
            options.push(value.to_owned());
        }
    }
    let merged = options.join(",");
    if let Some(index) = config_index {
        vars[index].1 = merged;
    } else {
        vars.push(("MANGOHUD_CONFIG".to_owned(), merged));
    }
}

fn steam_mangohud_profile_filename(title: &str, app_id: &str) -> String {
    let mut name = title
        .chars()
        .take(80)
        .map(|character| {
            if character.is_alphanumeric() || " -_().".contains(character) {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.trim_matches(|character| character == '.' || character == ' ');
    let name = if name.is_empty() { "Jogo Steam" } else { name };
    format!("{name} ({app_id}).conf")
}

fn write_steam_mangohud_profile(
    home: &Path,
    flatpak: bool,
    title: &str,
    app_id: &str,
    vars: &mut Vec<(String, String)>,
    backup_dir: &Path,
    backups: &mut Vec<BackupRecord>,
) -> Result<bool, String> {
    if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("appid Steam inválido ao gerar perfil MangoHud".into());
    }
    let config = vars
        .iter()
        .find(|(key, _)| key == "MANGOHUD_CONFIG")
        .map(|(_, value)| value.as_str())
        .unwrap_or_default();
    let options = config
        .split(',')
        .map(str::trim)
        .filter(|option| !option.is_empty())
        .collect::<Vec<_>>();
    if options.iter().any(|option| {
        option
            .chars()
            .any(|character| matches!(character, '\n' | '\r'))
    }) {
        return Err("A configuração MangoHud contém uma quebra de linha inválida.".into());
    }

    let config_root = if flatpak {
        home.join(".var/app/com.valvesoftware.Steam/config/MangoHud")
    } else {
        home.join(".config/MangoHud")
    };
    let profile_dir = config_root.join("Adrenalina");
    let filename = steam_mangohud_profile_filename(title, app_id);
    let profile_path = profile_dir.join(&filename);
    let marker = format!("# Adrenalina Steam profile: {filename}\n");
    let mut contents = marker.clone();
    contents.push_str(&options.join("\n"));
    contents.push('\n');

    let previous = match fs::read(&profile_path) {
        Ok(previous) => {
            if !previous.starts_with(marker.as_bytes()) {
                return Err(format!(
                    "O arquivo de perfil MangoHud {} já existe e não pertence ao Adrenalina; ele foi preservado.",
                    profile_path.display()
                ));
            }
            Some(previous)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("{}: {error}", profile_path.display())),
    };
    let changed = previous.as_deref() != Some(contents.as_bytes());
    if changed {
        save_backup(&profile_path, backup_dir, backups)?;
        atomic_write(&profile_path, contents.as_bytes())?;
    }

    let config_reference = if flatpak {
        format!("$XDG_CONFIG_HOME/MangoHud/Adrenalina/{filename}")
    } else {
        profile_path.to_string_lossy().into_owned()
    };
    vars.retain(|(key, _)| key != "MANGOHUD_CONFIG" && key != "MANGOHUD_CONFIGFILE");
    vars.push(("MANGOHUD_CONFIGFILE".into(), config_reference));
    Ok(changed)
}

fn steam_launch_profile_slug(title: &str) -> String {
    let mut slug = String::new();
    let mut separator = false;
    for character in title.trim().chars() {
        if character.is_alphanumeric() {
            if separator && !slug.is_empty() {
                slug.push('-');
            }
            slug.push(character);
            separator = false;
        } else {
            separator = true;
        }
    }
    if slug.is_empty() {
        "Jogo".to_owned()
    } else {
        slug
    }
}

fn steam_launch_profile_path(home: &Path, flatpak: bool, title: &str) -> PathBuf {
    let config_home = if flatpak {
        home.join(".var/app/com.valvesoftware.Steam/config")
    } else {
        host_environment_value("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"))
    };
    config_home
        .join("Adrenalina")
        .join(steam_launch_profile_slug(title))
}

fn steam_launch_profile_pointer(title: &str) -> String {
    let slug = steam_launch_profile_slug(title);
    format!("\"${{XDG_CONFIG_HOME:-$HOME/.config}}/Adrenalina/{slug}\" %command%")
}

fn launch_profile_header(app_id: &str, source_options: &str) -> String {
    let source_hex = source_options
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!(
        "#!/usr/bin/env bash\n# Adrenalina per-game launch profile v1\n# Steam AppID: {app_id}\n# Source LaunchOptions (hex): {source_hex}\n"
    )
}

fn decode_launch_profile(content: &str, expected_app_id: &str) -> Result<String, String> {
    let mut parts = content.splitn(5, '\n');
    let shebang = parts.next();
    let marker = parts.next();
    let app_id = parts.next();
    let source_header = parts.next();
    let expected_app_id_header = format!("# Steam AppID: {expected_app_id}");
    if shebang != Some("#!/usr/bin/env bash")
        || marker != Some("# Adrenalina per-game launch profile v1")
        || app_id != Some(expected_app_id_header.as_str())
    {
        return Err("O perfil de inicialização não pertence ao Adrenalina ou a este jogo.".into());
    }
    let encoded = source_header
        .and_then(|line| line.strip_prefix("# Source LaunchOptions (hex): "))
        .ok_or("O perfil Adrenalina não contém as opções de origem.")?;
    if encoded.len() % 2 != 0 {
        return Err("O perfil Adrenalina está truncado.".into());
    }
    let mut bytes = Vec::with_capacity(encoded.len() / 2);
    for pair in encoded.as_bytes().chunks(2) {
        let digit = |value: u8| match value {
            b'0'..=b'9' => Some(value - b'0'),
            b'a'..=b'f' => Some(value - b'a' + 10),
            _ => None,
        };
        let byte = digit(pair[0])
            .zip(digit(pair[1]))
            .map(|(high, low)| high << 4 | low)
            .ok_or("O perfil Adrenalina contém opções codificadas inválidas.")?;
        bytes.push(byte);
    }
    let source = String::from_utf8(bytes)
        .map_err(|_| "As opções salvas no perfil Adrenalina não são UTF-8.")?;
    if shell_tokens(&source)
        .iter()
        .filter(|(_, _, word)| word == "%command%")
        .count()
        != 1
    {
        return Err("O perfil Adrenalina precisa conter exatamente um %command%.".into());
    }
    let body = parts
        .next()
        .ok_or("O perfil Adrenalina não contém o comando executável.")?;
    let expected_body = format!("{}\n", source.replace("%command%", "\"$@\""));
    if body != expected_body {
        return Err(
            "O comando do perfil foi alterado manualmente; o Adrenalina preservou o arquivo."
                .into(),
        );
    }
    Ok(source)
}

fn read_steam_launch_profile(
    home: &Path,
    flatpak: bool,
    title: &str,
    app_id: &str,
    launch_options: &str,
) -> Result<String, String> {
    let slug = steam_launch_profile_slug(title);
    let profile_path_tokens = [
        format!("${{XDG_CONFIG_HOME:-$HOME/.config}}/Adrenalina/{slug}"),
        // Keep reading launch options written by earlier Adrenalina versions.
        format!("$XDG_CONFIG_HOME/Adrenalina/{slug}"),
        format!("$HOME/.config/Adrenalina/{slug}"),
    ];
    let tokens = shell_tokens(launch_options);
    let is_profile_pointer = tokens
        .first()
        .is_some_and(|(_, _, word)| profile_path_tokens.iter().any(|token| word == token))
        && tokens
            .get(1)
            .is_some_and(|(_, _, word)| word == "%command%");
    if !is_profile_pointer {
        return Ok(launch_options.to_owned());
    }
    let path = steam_launch_profile_path(home, flatpak, title);
    let mut source = match fs::read_to_string(&path) {
        Ok(content) => decode_launch_profile(&content, app_id)?,
        // Recover broken pointers from earlier installs when reapplying the
        // game settings. Arguments saved after %command% still belong to Steam.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "%command%".to_owned(),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let trailing_args = &launch_options[tokens[1].1..];
    if !trailing_args.trim().is_empty() {
        source.push_str(trailing_args);
    }
    Ok(source)
}

fn write_steam_launch_profile(
    home: &Path,
    flatpak: bool,
    title: &str,
    app_id: &str,
    source_options: &str,
    backup_dir: &Path,
    backups: &mut Vec<BackupRecord>,
) -> Result<bool, String> {
    if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("appid Steam inválido ao gerar perfil de inicialização".into());
    }
    if source_options.contains('\0') {
        return Err("As opções de inicialização contêm um byte NUL inválido.".into());
    }
    let command_count = shell_tokens(source_options)
        .iter()
        .filter(|(_, _, word)| word == "%command%")
        .count();
    if command_count != 1 {
        return Err("As opções de inicialização precisam conter exatamente um %command%.".into());
    }

    use std::os::unix::fs::PermissionsExt;
    let path = steam_launch_profile_path(home, flatpak, title);
    let header = launch_profile_header(app_id, source_options);
    let executable_body = source_options.replace("%command%", "\"$@\"");
    let contents = format!("{header}{executable_body}\n");
    let existing = match fs::read(&path) {
        Ok(existing) => {
            let existing_text = String::from_utf8_lossy(&existing);
            if !existing_text
                .starts_with("#!/usr/bin/env bash\n# Adrenalina per-game launch profile v1\n")
            {
                return Err(format!(
                    "O arquivo de perfil {} já existe e não pertence ao Adrenalina; ele foi preservado.",
                    path.display()
                ));
            }
            decode_launch_profile(&existing_text, app_id)?;
            Some(existing)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let changed = existing.as_deref() != Some(contents.as_bytes());
    if changed {
        save_backup(&path, backup_dir, backups)?;
        atomic_write(&path, contents.as_bytes())?;
    }
    let mut permissions = fs::metadata(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let metadata = fs::metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Err(format!(
            "O perfil de inicialização não ficou executável em {}.",
            path.display()
        ));
    }
    Ok(changed)
}

fn has_adrenalina_launch_settings(options: &str) -> bool {
    const MANAGED_ENV: &[&str] = &[
        "MANGOHUD",
        "MANGOHUD_CONFIG",
        "MANGOHUD_CONFIGFILE",
        "ENABLE_VKBASALT",
        "VKBASALT_CONFIG_FILE",
        "VKBASALT_LOG_FILE",
        "VKBASALT_LOG_LEVEL",
        "VK_ADD_IMPLICIT_LAYER_PATH",
        "MESA_VK_WSI_PRESENT_MODE",
        "ENABLE_LAYER_MESA_ANTI_LAG",
        "PROTON_USE_OPTISCALER",
        "PROTON_OPTISCALER_CONFIG",
        "PROTON_OPTISCALER_NAME",
        "PROTON_FSR4_UPGRADE",
        "PROTON_FFX4_UPGRADE",
        "DXIL_SPIRV_CONFIG",
    ];
    shell_tokens(options).iter().any(|(_, _, word)| {
        word.split_once('=')
            .is_some_and(|(key, _)| MANAGED_ENV.contains(&key))
            || word.contains("/MangoHud/emberhud")
            || word.contains("/MangoHud/embergamescope-v1")
            || word.contains("/MangoHud/embergamescope-v1-native")
            || word == "mangohud"
    })
}

fn remove_steam_launch_profile(
    home: &Path,
    flatpak: bool,
    title: &str,
    app_id: &str,
    backup_dir: &Path,
    backups: &mut Vec<BackupRecord>,
) -> Result<bool, String> {
    let path = steam_launch_profile_path(home, flatpak, title);
    match fs::read_to_string(&path) {
        Ok(content) => {
            decode_launch_profile(&content, app_id)?;
            save_backup(&path, backup_dir, backups)?;
            fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn write_undo_manifest(directory: &Path, records: &[BackupRecord]) -> Result<(), String> {
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec_pretty(records).map_err(|error| error.to_string())?;
    fs::write(directory.join("undo.json"), bytes).map_err(|error| error.to_string())
}

pub fn apply_selected(home: &Path, targets: &[GameTarget]) -> ApplyResult {
    let mut result = ApplyResult::default();
    for target in targets {
        if is_game_configured(home, target) {
            result.already_configured += 1;
            continue;
        }
        match super::game_library::enable_automatic_measurement(home, target) {
            Ok(()) => result.configured += 1,
            Err(error) => result.failures.push(format!("{}: {error}", target.title)),
        }
    }
    if result.configured > 0 {
        result.backup_dir = Some(data_dir(home));
    }
    result
}

pub fn undo_latest(home: &Path) -> Result<usize, String> {
    let root = data_dir(home);
    let mut dirs: Vec<_> = fs::read_dir(&root)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("undo.json").is_file())
        .collect();
    dirs.sort();
    let directory = dirs.pop().ok_or("nenhum backup disponível")?;
    let records: Vec<BackupRecord> = serde_json::from_slice(
        &fs::read(directory.join("undo.json")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let mut restored = 0;
    for record in records {
        match record.backup {
            Some(backup) => {
                fs::copy(backup, &record.destination)
                    .map_err(|error| format!("{}: {error}", record.destination.display()))?;
            }
            None if record.destination.exists() => fs::remove_file(&record.destination)
                .map_err(|error| format!("{}: {error}", record.destination.display()))?,
            None => {}
        }
        restored += 1;
    }
    let _ = fs::remove_file(directory.join("undo.json"));
    Ok(restored)
}

pub fn show_apply_dialog_with_completion(
    targets: Vec<GameTarget>,
    on_complete: impl Fn(ApplyResult) + 'static,
) {
    use gtk::prelude::*;
    let window = gtk::Window::builder()
        .title("Ativar MangoHud nos jogos")
        .default_width(520)
        .default_height(560)
        .modal(true)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);
    let intro = gtk::Label::new(Some(
        "Revise os jogos que receberão MangoHud. Steam precisa estar completamente fechada. As alterações terão backup e poderão ser desfeitas.",
    ));
    intro.set_wrap(true);
    intro.set_halign(gtk::Align::Start);
    content.append(&intro);
    if targets.is_empty() {
        let empty = gtk::Label::new(Some("Nenhum jogo compatível encontrado na biblioteca."));
        empty.set_halign(gtk::Align::Start);
        content.append(&empty);
    }
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_vexpand(true);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    let mut rows = Vec::new();
    for target in targets {
        let check = gtk::CheckButton::with_label(&target.title);
        check.set_active(true);
        check.set_margin_top(6);
        check.set_margin_bottom(6);
        check.set_margin_start(8);
        check.set_margin_end(8);
        let badge = match (&target.steam_app_id, &target.heroic_id) {
            (Some(_), Some(_)) => "Steam + Heroic",
            (Some(_), None) => "Steam",
            (None, Some(_)) => "Heroic",
            _ => "",
        };
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        check.set_hexpand(true);
        line.append(&check);
        let origin = gtk::Label::new(Some(badge));
        origin.add_css_class("ember-muted");
        line.append(&origin);
        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&line));
        list.append(&row);
        rows.push((target, check));
    }
    scroller.set_child(Some(&list));
    content.append(&scroller);
    let result_label = gtk::Label::new(Some("Nenhuma alteração aplicada."));
    result_label.set_wrap(true);
    result_label.set_halign(gtk::Align::Start);
    content.append(&result_label);
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let apply = gtk::Button::with_label("Aplicar aos selecionados");
    apply.add_css_class("suggested-action");
    let undo = gtk::Button::with_label("Desfazer última aplicação");
    actions.append(&apply);
    actions.append(&undo);
    content.append(&actions);
    window.set_child(Some(&content));

    let label = result_label.clone();
    let on_complete = std::rc::Rc::new(on_complete);
    apply.connect_clicked(move |_| {
        let selected: Vec<_> = rows.iter().filter(|(_, check)| check.is_active()).map(|(target, _)| target.clone()).collect();
        if selected.is_empty() { label.set_label("Selecione ao menos um jogo."); return; }
        label.set_label("Aplicando configurações e criando backups…");
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(apply_selected(&home, &selected)); });
        let label = label.clone();
        let on_complete = on_complete.clone();
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(60), move || match rx.try_recv() {
            Ok(result) => {
                let failures = if result.failures.is_empty() { "nenhuma falha".into() } else { result.failures.join("; ") };
                let backup = result.backup_dir.as_ref().map(|path| format!(" Backup: {}", path.display())).unwrap_or_default();
                let override_hint = if result.failures.is_empty() { String::new() } else { " Para erros de permissão, a mensagem indica o override necessário; consulte README para os caminhos previstos.".into() };
                label.set_label(&format!("Configurados: {} · já estavam ativos: {} · falhas: {}. {failures}{backup}{override_hint}", result.configured, result.already_configured, result.failures.len()));
                on_complete(result);
                gtk::glib::ControlFlow::Break
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => gtk::glib::ControlFlow::Break,
        });
    });

    let label = result_label;
    undo.connect_clicked(move |_| {
        label.set_label("Restaurando backup…");
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(undo_latest(&home));
        });
        let label = label.clone();
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(60), move || {
            match rx.try_recv() {
                Ok(Ok(count)) => {
                    label.set_label(&format!(
                        "Backup desfeito: {count} arquivo(s) restaurado(s)."
                    ));
                    gtk::glib::ControlFlow::Break
                }
                Ok(Err(error)) => {
                    label.set_label(&format!("Não foi possível desfazer: {error}"));
                    gtk::glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => gtk::glib::ControlFlow::Break,
            }
        });
    });
    window.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proton_mapping_preserves_store_games_and_uses_unsigned_shortcut_id() {
        let original = r#""InstallConfigStore" { "Software" { "Valve" { "Steam" {
            "CompatToolMapping" { "381210" { "name" "existing-proton" "priority" "250" } }
            "OtherSetting" "keep me"
        } } } }"#;
        let updated = merge_steam_compat_tool(original, "2419140711", "GE-Proton-test").unwrap();
        let mut parsed = parse_vdf(&updated).unwrap();
        let steam = object_at_mut(
            &mut parsed,
            &["InstallConfigStore", "Software", "Valve", "Steam"],
        )
        .unwrap();
        assert!(steam.iter().any(|(key, value)| key == "OtherSetting"
            && matches!(value, VdfValue::Scalar(value) if value == "keep me")));
        let mapping = object_at_mut(
            &mut parsed,
            &[
                "InstallConfigStore",
                "Software",
                "Valve",
                "Steam",
                "CompatToolMapping",
            ],
        )
        .unwrap();
        assert_eq!(mapping.len(), 2);
        for (id, tool) in [
            ("381210", "existing-proton"),
            ("2419140711", "GE-Proton-test"),
        ] {
            let (_, VdfValue::Object(fields)) = mapping.iter().find(|(key, _)| key == id).unwrap()
            else {
                panic!("invalid mapping")
            };
            assert!(fields.iter().any(|(key, value)| key == "name"
                && matches!(value, VdfValue::Scalar(value) if value == tool)));
        }
        assert_eq!(
            merge_steam_compat_tool(&updated, "2419140711", "GE-Proton-test").unwrap(),
            updated
        );
    }

    #[test]
    fn shortcut_preferences_roundtrip_binary_config_and_reject_concurrent_changes() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ember-shortcut-profile-{}-{nonce}",
            std::process::id()
        ));
        let path = root.join("userdata/123/config/shortcuts.vdf");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let bytes = include_bytes!("../../../tests/fixtures/steam_shortcuts/shortcuts.vdf");
        fs::write(&path, bytes).unwrap();
        let target = GameTarget {
            title: "Fixture".into(),
            steam_app_id: Some("4045620583".into()),
            steam_root: Some(root.clone()),
            heroic_id: None,
            steam_shortcut: true,
            steam_shortcut_user: Some("123".into()),
        };
        assert_eq!(
            target_steam_config_paths(&root, &target).unwrap(),
            vec![path.clone()]
        );
        let (mut config, original) = load_steam_launch_config(&path, &target).unwrap();
        let apps = object_at_mut(
            &mut config,
            &[
                "UserLocalConfigStore",
                "Software",
                "Valve",
                "Steam",
                "apps",
                "4045620583",
            ],
        )
        .unwrap();
        let options =
            "MANGOHUD=1 MANGOHUD_CONFIG=fps_limit=60 ENABLE_VKBASALT=1 %command% --keep-original";
        set_vdf_scalar(apps, "LaunchOptions", options);
        save_steam_launch_config(&path, &target, &config, original.as_deref(), options).unwrap();
        let preferences = read_game_launch_preferences(&root, &target).unwrap();
        assert_eq!(preferences.get("MANGOHUD").map(String::as_str), Some("1"));
        assert_eq!(
            preferences.get("ENABLE_VKBASALT").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            super::super::steam_shortcuts::parse(&fs::read(&path).unwrap()).unwrap(),
            super::super::steam_shortcuts::parse(bytes).unwrap()
        );
        assert!(
            save_steam_launch_config(&path, &target, &config, original.as_deref(), "different")
                .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recognizes_distroshelf_steam_launcher_without_shell_execution() {
        let command = distrobox_steam_shutdown(
            "\"/home/test/Distro Shelf/distrobox-enter\" -n Ubuntu -- /usr/bin/steam %U",
        )
        .unwrap();
        assert_eq!(
            command,
            [
                "/home/test/Distro Shelf/distrobox-enter",
                "-n",
                "Ubuntu",
                "--",
                "/usr/bin/steam",
                "-shutdown"
            ]
        );
        assert!(distrobox_steam_shutdown("sh -c 'steam -shutdown'").is_none());
        assert!(
            distrobox_steam_shutdown("/usr/bin/distrobox-enter -n Ubuntu -- /usr/bin/other %U")
                .is_none()
        );
        assert!(distrobox_steam_shutdown("/usr/bin/distrobox-enter -n -bad -- steam").is_none());
    }

    #[test]
    fn same_appid_profiles_are_scoped_to_the_selected_steam() {
        let home = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/steam_dual/home");
        assert_eq!(steam_installations(&home).len(), 2);
        for (relative, expected) in [
            (".local/share/Steam", "1"),
            (".var/app/com.valvesoftware.Steam/.local/share/Steam", "0"),
        ] {
            let root = home.join(relative);
            let target = GameTarget {
                title: "Dual Demo".into(),
                steam_app_id: Some("42".into()),
                steam_root: Some(root.clone()),
                heroic_id: None,
                steam_shortcut: false,
                steam_shortcut_user: None,
            };
            assert_eq!(steam_root_for_target(&home, &target).unwrap(), root);
            let paths = target_steam_config_paths(&home, &target).unwrap();
            assert_eq!(paths.len(), 1);
            assert!(paths[0].starts_with(&root));
            assert_eq!(
                read_game_launch_preferences(&home, &target).unwrap()["MANGOHUD"],
                expected
            );
        }
        let legacy = GameTarget {
            title: "Dual Demo".into(),
            steam_app_id: Some("42".into()),
            steam_root: None,
            heroic_id: None,
            steam_shortcut: false,
            steam_shortcut_user: None,
        };
        assert!(steam_root_for_target(&home, &legacy).is_err());
    }

    #[test]
    fn reshade_catalog_has_seventy_unique_effects_and_selection_is_validated() {
        assert_eq!(VK_BASALT_RESHADE_EFFECTS.len(), 70);
        let names = VK_BASALT_RESHADE_EFFECTS
            .iter()
            .map(|effect| effect.name)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(names.len(), 70);
        assert_eq!(
            requested_vkbasalt_effects(&[(
                "EMBERGPU_VKBASALT_EFFECTS".into(),
                "Vibrance,AdaptiveFog,Vibrance".into(),
            )])
            .unwrap(),
            ["Vibrance", "AdaptiveFog"]
        );
        assert!(
            requested_vkbasalt_effects(&[(
                "EMBERGPU_VKBASALT_EFFECTS".into(),
                "NotAnEffect".into(),
            )])
            .is_err()
        );
    }

    #[test]
    fn writes_selected_reshade_shader_paths_into_game_vkbasalt_config() {
        let unique = format!(
            "ember-vkbasalt-effects-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let temp = std::env::temp_dir().join(unique);
        let home = temp.join("home");
        let runtime = temp.join("runtime");
        let shader_dir = runtime.join("share/reshade-shaders/Shaders");
        fs::create_dir_all(&shader_dir).unwrap();
        fs::write(shader_dir.join("ReShade.fxh"), "// fixture").unwrap();
        fs::write(shader_dir.join("Vibrance.fx"), "// fixture").unwrap();
        let config = write_game_vkbasalt_config(
            &home,
            "com.valvesoftware.Steam",
            "123",
            false,
            &runtime,
            false,
            None,
            &["Vibrance".into()],
            0.4,
        )
        .unwrap();
        let contents = fs::read_to_string(config).unwrap();
        assert!(contents.contains("effects = embergpu_Vibrance"));
        assert!(contents.contains("embergpu_Vibrance = \""));
        assert!(contents.contains("reshadeIncludePath = \""));
        assert!(contents.contains("reshadeTexturePath = \""));
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn detects_flatpak_steam_from_host_application_list() {
        assert!(flatpak_steam_is_listed(
            "io.github.HawkofLight.EmberGPU\ncom.valvesoftware.Steam\n"
        ));
        assert!(!flatpak_steam_is_listed("io.github.HawkofLight.EmberGPU\n"));
        assert!(!flatpak_steam_is_listed(""));
    }

    #[test]
    fn treats_pressure_vessel_and_game_launch_commands_as_active_games() {
        assert!(process_list_has_running_steam_game(
            "steam -applaunch 123\n"
        ));
        assert!(process_list_has_running_steam_game(
            "pressure-vessel-wrap --filesystem=/tmp/game"
        ));
        assert!(process_list_has_running_steam_game(
            "/games/SteamLibrary/steamapps/common/Example/game.exe"
        ));
        assert!(!process_list_has_running_steam_game(
            "steamwebhelper -no-cef-sandbox"
        ));
    }

    #[test]
    fn recognizes_steam_flatpak_configuration_path() {
        assert!(is_steam_flatpak_config(Path::new(
            "/home/test/.var/app/com.valvesoftware.Steam/config/config.vdf"
        )));
        assert!(!is_steam_flatpak_config(Path::new(
            "/home/test/.steam/steam/config/config.vdf"
        )));
    }

    #[test]
    fn detects_user_layer_selected_for_system_runtime_with_exact_arch_and_branch() {
        let listing =
            include_str!("../../../tests/fixtures/mangohud/flatpak_runtime_extensions.txt");
        assert!(listing.contains("Installation: user"));
        assert!(runtime_listing_has_mangohud(
            "org.freedesktop.Platform/x86_64/26.08",
            listing
        ));
        assert!(!runtime_listing_has_mangohud(
            "org.freedesktop.Platform/x86_64/25.08",
            listing
        ));
        assert!(!runtime_listing_has_mangohud(
            "org.freedesktop.Platform/aarch64/26.08",
            listing
        ));
        assert!(!runtime_listing_has_mangohud(
            "org.freedesktop.Platform/x86_64/26.08",
            ""
        ));
    }

    #[test]
    fn upgrades_owned_wrapper_with_backup_and_preserves_custom_helpers() {
        let root = std::env::temp_dir().join(format!("ember-wrapper-{}", timestamp()));
        let path = root.join(".var/app/com.valvesoftware.Steam/config/MangoHud/emberhud");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let backup_dir = root.join("backups");
        fs::create_dir_all(&backup_dir).unwrap();
        fs::write(&path, LEGACY_STEAM_WRAPPER).unwrap();
        let mut backups = Vec::new();
        install_steam_flatpak_wrapper(&root, &backup_dir, &mut backups).unwrap();
        assert_eq!(fs::read(&path).unwrap(), STEAM_WRAPPER);
        assert_eq!(
            fs::read(backups[0].backup.as_ref().unwrap()).unwrap(),
            LEGACY_STEAM_WRAPPER
        );
        install_steam_flatpak_wrapper(&root, &backup_dir, &mut backups).unwrap();
        assert_eq!(backups.len(), 1);
        let previous_release = b"#!/bin/sh\n# Adrenalina launcher: legacy runtime\nexec \"$@\"\n";
        fs::write(&path, previous_release).unwrap();
        let mut migration_backups = Vec::new();
        install_steam_flatpak_wrapper(&root, &backup_dir, &mut migration_backups).unwrap();
        assert_eq!(fs::read(&path).unwrap(), STEAM_WRAPPER);
        assert_eq!(migration_backups.len(), 1);
        assert_eq!(
            fs::read(migration_backups[0].backup.as_ref().unwrap()).unwrap(),
            previous_release
        );
        fs::write(&path, "#!/bin/sh\necho custom\n").unwrap();
        assert!(install_steam_flatpak_wrapper(&root, &backup_dir, &mut backups).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "#!/bin/sh\necho custom\n"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn wrapper_delegates_to_upstream_preserving_config_and_arguments() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("ember-launch-{}", timestamp()));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let runner = bin.join("mangohud");
        fs::write(
            &runner,
            include_bytes!("../../../tests/fixtures/mangohud/fake_runner.sh"),
        )
        .unwrap();
        fs::set_permissions(&runner, fs::Permissions::from_mode(0o755)).unwrap();
        let wrapper = root.join("emberhud");
        fs::write(&wrapper, STEAM_WRAPPER).unwrap();
        fs::write(root.join("MangoHud.conf"), "autostart_log=1\n").unwrap();
        let output = Command::new("/bin/bash")
            .arg(&wrapper)
            .args([
                "/game path/Slime Split.x86_64",
                "--name",
                "value with spaces",
                "$literal",
            ])
            .env("PATH", &bin)
            .env("MANGOHUD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!(
                "config={}\narg=/game path/Slime Split.x86_64\narg=--name\narg=value with spaces\narg=$literal\n",
                root.join("MangoHud.conf").display()
            )
        );
        assert!(
            fs::read_to_string(root.join("emberhud-launch.log"))
                .unwrap()
                .contains("runner=")
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn steam_launch_options_are_transformed_safely() {
        assert_eq!(
            transform_launch_options("-novid %command%"),
            "-novid mangohud %command%"
        );
        assert_eq!(transform_launch_options(""), "mangohud %command%");
        assert_eq!(
            transform_launch_options("mangohud %command%"),
            "mangohud %command%"
        );
        assert_eq!(
            transform_launch_options("-foo %command% --tail"),
            "-foo mangohud %command% --tail"
        );
        assert_eq!(
            transform_launch_options("-gamepath \"/games/My Game\" %command%"),
            "-gamepath \"/games/My Game\" mangohud %command%"
        );
        assert_eq!(
            transform_flatpak_launch_options("-novid %command%"),
            "-novid \"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%"
        );
        assert_eq!(
            transform_flatpak_launch_options("MANGOHUD=1 %command%"),
            "MANGOHUD=1 \"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%"
        );
        assert_eq!(
            transform_flatpak_launch_options("\"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%"),
            "\"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%"
        );
        assert_eq!(
            transform_flatpak_launch_options("MANGOHUD=1 MANGOHUD_CONFIG=fps_limit=30 %command%"),
            "MANGOHUD=1 MANGOHUD_CONFIG=fps_limit=30 \"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%"
        );
    }

    #[test]
    fn game_profile_environment_wraps_flatpak_launcher_instead_of_becoming_its_arguments() {
        let existing = "\"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%";
        let vars = vec![
            ("MANGOHUD".into(), "1".into()),
            ("MANGOHUD_CONFIG".into(), "fps_limit=30".into()),
            ("ENABLE_VKBASALT".into(), "1".into()),
        ];
        assert_eq!(
            merge_environment(existing, &vars),
            "MANGOHUD=1 MANGOHUD_CONFIG=fps_limit=30 ENABLE_VKBASALT=1 \"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%"
        );
    }

    #[test]
    fn flatpak_launch_options_point_to_a_named_per_game_profile() {
        let vars = vec![
            ("MANGOHUD".into(), "1".into()),
            (
                "MANGOHUD_CONFIGFILE".into(),
                "$XDG_CONFIG_HOME/MangoHud/Adrenalina/Cyberpunk 2077 (1091500).conf".into(),
            ),
        ];
        assert_eq!(
            merge_environment("\"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%", &vars),
            "MANGOHUD=1 MANGOHUD_CONFIGFILE=\"$XDG_CONFIG_HOME/MangoHud/Adrenalina/Cyberpunk 2077 (1091500).conf\" \"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command%"
        );
    }

    #[test]
    fn gamescope_profile_hint_is_replaced_instead_of_duplicated() {
        let existing = "EMBERGPU_GAMESCOPE_PROFILE='old json' %command%";
        let vars = vec![("EMBERGPU_GAMESCOPE_PROFILE".into(), "new json".into())];
        assert_eq!(
            merge_environment(existing, &vars),
            "EMBERGPU_GAMESCOPE_PROFILE='new json' %command%"
        );
    }

    #[test]
    fn optiscaler_environment_preserves_its_semicolon_config_as_one_assignment() {
        let existing = "PROTON_USE_OPTISCALER=1 PROTON_OPTISCALER_CONFIG='Upscalers.Dx12Upscaler=dlss;FrameGen.FGInput=fsrfg' %command%";
        let vars = vec![
            ("PROTON_USE_OPTISCALER".into(), "1".into()),
            (
                "PROTON_OPTISCALER_CONFIG".into(),
                "Upscalers.Dx12Upscaler=ffx;FrameGen.FGInput=upscaler".into(),
            ),
        ];
        let merged = merge_environment(existing, &vars);
        assert_eq!(
            merged,
            "PROTON_USE_OPTISCALER=1 PROTON_OPTISCALER_CONFIG='Upscalers.Dx12Upscaler=ffx;FrameGen.FGInput=upscaler' %command%"
        );
        let tokens = shell_tokens(&merged);
        assert!(tokens.iter().any(|(_, _, word)| {
            word == "PROTON_OPTISCALER_CONFIG=Upscalers.Dx12Upscaler=ffx;FrameGen.FGInput=upscaler"
        }));
    }

    #[test]
    fn launch_option_spacing_compacts_old_gaps_and_preserves_quoted_arguments() {
        let options = "       GAME_TITLE=1    \"$XDG_CONFIG_HOME/MangoHud/emberhud\"       %command%   --name \"Slime Break Demo\"    ";
        assert_eq!(
            normalize_launch_option_spacing(options),
            "GAME_TITLE=1 \"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command% --name \"Slime Break Demo\""
        );
    }

    #[test]
    fn per_game_mangohud_profile_keeps_logging_and_hides_overlay_transparently() {
        let mut vars = vec![
            ("MANGOHUD".into(), "1".into()),
            ("MANGOHUD_CONFIG".into(), "fps_limit=30,no_display".into()),
        ];
        ensure_mangohud_logging(&mut vars, Path::new("/home/user/mangologs"));
        let config = &vars
            .iter()
            .find(|(key, _)| key == "MANGOHUD_CONFIG")
            .unwrap()
            .1;
        assert!(config.contains("fps_limit=30"));
        assert!(config.contains("autostart_log=1"));
        assert!(config.contains("log_interval=100"));
        assert!(config.contains("output_folder=/home/user/mangologs"));
        assert!(config.contains("frametime"));
        assert!(config.contains("alpha=0"));
        assert!(config.contains("background_alpha=0"));
        assert!(!config.contains("no_display"));
    }

    #[test]
    fn steam_mangohud_profile_is_named_for_the_game_and_written_as_lines() {
        let root = std::env::temp_dir().join(format!("ember-profile-{}", timestamp()));
        let home = root.join("home");
        let backup_dir = root.join("backups");
        let mut vars = vec![
            ("MANGOHUD".into(), "1".into()),
            (
                "MANGOHUD_CONFIG".into(),
                "fps,frametime,fps_limit=30".into(),
            ),
        ];
        let mut backups = Vec::new();
        let changed = write_steam_mangohud_profile(
            &home,
            false,
            "Cyberpunk 2077",
            "1091500",
            &mut vars,
            &backup_dir,
            &mut backups,
        )
        .unwrap();

        let expected_path = home.join(".config/MangoHud/Adrenalina/Cyberpunk 2077 (1091500).conf");
        assert!(changed);
        assert!(!vars.iter().any(|(key, _)| key == "MANGOHUD_CONFIG"));
        assert_eq!(
            vars.iter()
                .find(|(key, _)| key == "MANGOHUD_CONFIGFILE")
                .map(|(_, value)| value.as_str()),
            Some(expected_path.to_str().unwrap())
        );
        assert_eq!(
            fs::read_to_string(&expected_path).unwrap(),
            "# Adrenalina Steam profile: Cyberpunk 2077 (1091500).conf\nfps\nframetime\nfps_limit=30\n"
        );

        // A new application pass rebuilds the requested options from the UI;
        // the previous call has replaced the source config with CONFIGFILE.
        let mut vars_again = vec![
            ("MANGOHUD".into(), "1".into()),
            (
                "MANGOHUD_CONFIG".into(),
                "fps,frametime,fps_limit=30".into(),
            ),
        ];
        let changed_again = write_steam_mangohud_profile(
            &home,
            false,
            "Cyberpunk 2077",
            "1091500",
            &mut vars_again,
            &backup_dir,
            &mut backups,
        )
        .unwrap();
        assert!(!changed_again);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn flatpak_steam_profile_uses_the_steam_config_directory_and_xdg_path() {
        let root = std::env::temp_dir().join(format!("ember-flatpak-profile-{}", timestamp()));
        let home = root.join("home");
        let mut vars = vec![("MANGOHUD_CONFIG".into(), "fps,frametime".into())];
        let changed = write_steam_mangohud_profile(
            &home,
            true,
            "Hades II",
            "1145350",
            &mut vars,
            &root.join("backups"),
            &mut Vec::new(),
        )
        .unwrap();
        let expected = home.join(
            ".var/app/com.valvesoftware.Steam/config/MangoHud/Adrenalina/Hades II (1145350).conf",
        );
        assert!(changed);
        assert!(expected.is_file());
        assert_eq!(
            vars.iter()
                .find(|(key, _)| key == "MANGOHUD_CONFIGFILE")
                .map(|(_, value)| value.as_str()),
            Some("$XDG_CONFIG_HOME/MangoHud/Adrenalina/Hades II (1145350).conf")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_steam_profile_keeps_external_game_arguments() {
        let home = Path::new("/nonexistent");
        assert_eq!(
            read_steam_launch_profile(
                home,
                true,
                "Cyberpunk 2077",
                "2419140711",
                r#""$XDG_CONFIG_HOME/Adrenalina/Cyberpunk-2077" %command% --skip-launcher"#,
            )
            .unwrap(),
            "%command% --skip-launcher"
        );
    }

    #[test]
    fn steam_launch_options_point_to_a_short_adrenalina_game_profile() {
        let root = std::env::temp_dir().join(format!("ember-launch-profile-{}", timestamp()));
        let home = root.join("home");
        let source = "MANGOHUD=1 \"$XDG_CONFIG_HOME/MangoHud/emberhud\" %command% --keep";
        let profile_path = steam_launch_profile_path(&home, false, "Cyberpunk 2077");
        let expected_pointer =
            "\"${XDG_CONFIG_HOME:-$HOME/.config}/Adrenalina/Cyberpunk-2077\" %command%";
        let legacy_pointer = "\"$XDG_CONFIG_HOME/Adrenalina/Cyberpunk-2077\" %command%";
        let mut backups = Vec::new();

        assert_eq!(
            steam_launch_profile_slug("Cyberpunk 2077"),
            "Cyberpunk-2077"
        );
        assert_eq!(
            steam_launch_profile_pointer("Cyberpunk 2077"),
            expected_pointer
        );
        assert!(
            write_steam_launch_profile(
                &home,
                false,
                "Cyberpunk 2077",
                "1091500",
                source,
                &root.join("backups"),
                &mut backups,
            )
            .unwrap()
        );
        let contents = fs::read_to_string(&profile_path).unwrap();
        assert!(
            contents.contains("MANGOHUD=1 \"$XDG_CONFIG_HOME/MangoHud/emberhud\" \"$@\" --keep")
        );
        assert_eq!(
            read_steam_launch_profile(&home, false, "Cyberpunk 2077", "1091500", expected_pointer,)
                .unwrap(),
            source
        );
        assert_eq!(
            read_steam_launch_profile(&home, false, "Cyberpunk 2077", "1091500", legacy_pointer,)
                .unwrap(),
            source
        );
        assert_eq!(
            read_steam_launch_profile(
                &home,
                false,
                "Cyberpunk 2077",
                "1091500",
                &format!("{expected_pointer} --extra-game-argument"),
            )
            .unwrap(),
            format!("{source} --extra-game-argument")
        );

        // Applying the same profile again is stable and does not generate a
        // backup or rewrite the user's file unnecessarily.
        assert!(
            !write_steam_launch_profile(
                &home,
                false,
                "Cyberpunk 2077",
                "1091500",
                source,
                &root.join("backups"),
                &mut backups,
            )
            .unwrap()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn steam_launch_profile_refuses_title_collisions_and_manual_edits() {
        let root =
            std::env::temp_dir().join(format!("ember-launch-profile-collision-{}", timestamp()));
        let home = root.join("home");
        let source = "ENABLE_LAYER_MESA_ANTI_LAG=1 %command%";
        let profile_path = steam_launch_profile_path(&home, false, "Cyberpunk 2077");
        write_steam_launch_profile(
            &home,
            false,
            "Cyberpunk 2077",
            "1091500",
            source,
            &root.join("backups"),
            &mut Vec::new(),
        )
        .unwrap();

        let collision = write_steam_launch_profile(
            &home,
            false,
            "Cyberpunk 2077",
            "999999",
            source,
            &root.join("backups"),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(collision.contains("não pertence ao Adrenalina ou a este jogo"));

        let mut edited = fs::read_to_string(&profile_path).unwrap();
        edited.push_str("# manual edit\n");
        fs::write(&profile_path, &edited).unwrap();
        let error = read_steam_launch_profile(
            &home,
            false,
            "Cyberpunk 2077",
            "1091500",
            &steam_launch_profile_pointer("Cyberpunk 2077"),
        )
        .unwrap_err();
        assert!(error.contains("alterado manualmente"));
        assert_eq!(fs::read_to_string(&profile_path).unwrap(), edited);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn steam_profile_filename_is_sanitized_and_foreign_files_are_preserved() {
        assert_eq!(
            steam_mangohud_profile_filename("../Cyberpunk/2077", "1091500"),
            "_Cyberpunk_2077 (1091500).conf"
        );

        let root = std::env::temp_dir().join(format!("ember-profile-collision-{}", timestamp()));
        let home = root.join("home");
        let profile = home.join(".config/MangoHud/Adrenalina/Cyberpunk 2077 (1091500).conf");
        fs::create_dir_all(profile.parent().unwrap()).unwrap();
        fs::write(&profile, "# personal MangoHud profile\nfps\n").unwrap();
        let mut vars = vec![("MANGOHUD_CONFIG".into(), "fps,frametime".into())];
        let error = write_steam_mangohud_profile(
            &home,
            false,
            "Cyberpunk 2077",
            "1091500",
            &mut vars,
            &root.join("backups"),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(error.contains("não pertence ao Adrenalina"));
        assert_eq!(
            fs::read_to_string(profile).unwrap(),
            "# personal MangoHud profile\nfps\n"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_per_game_cas_sharpness_and_validates_requested_range() {
        assert_eq!(
            parse_vkbasalt_sharpness("effects = cas\ncasSharpness = 0.75\n").unwrap(),
            0.75
        );
        assert_eq!(requested_vkbasalt_sharpness(&[]).unwrap(), 0.4);
        assert!(
            requested_vkbasalt_sharpness(&[("VKBASALT_CAS_SHARPNESS".into(), "1.2".into())])
                .is_err()
        );
    }

    #[test]
    fn parses_actual_steam_localconfig_shape() {
        let mut root = parse_vdf("\"UserLocalConfigStore\" { \"Software\" { \"Valve\" { \"Steam\" { \"apps\" { \"123\" { \"LaunchOptions\" \"-novid %command%\" } } } } } }").unwrap();
        let apps = object_at_mut(
            &mut root,
            &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"],
        )
        .unwrap();
        let game = apps.iter_mut().find(|(key, _)| key == "123").unwrap();
        let VdfValue::Object(fields) = &mut game.1 else {
            panic!("app node must be object")
        };
        let launch = fields
            .iter_mut()
            .find(|(key, _)| key == "LaunchOptions")
            .unwrap();
        launch.1 = VdfValue::Scalar(transform_launch_options("-novid %command%"));
        let encoded = serialize_vdf(&root);
        assert_eq!(parse_vdf(&encoded).unwrap(), root);
        assert!(encoded.contains("-novid mangohud %command%"));
    }
    #[test]
    fn config_merge_preserves_existing_keys() {
        let result =
            merge_mangohud_config("vsync=1\nfps_limit=60\n", Path::new("/home/user/mangologs"));
        assert!(result.contains("vsync=1"));
        assert!(result.contains("output_folder=/home/user/mangologs"));
        assert!(result.contains("frametime"));
        assert!(result.contains("alpha=0"));
        assert!(result.contains("background_alpha=0"));
    }

    #[test]
    fn readonly_filesystem_errors_include_flatpak_override_hint() {
        let path = Path::new("/home/user/.var/app/example/config/MangoHud/MangoHud.conf");
        let message = with_permission_hint(path, "Read-only file system (os error 30)".into());
        assert!(message.contains("flatpak override --user --filesystem="));
    }
}

/// Read-only capability discovery. A global Steam default alone does not prove
/// that a particular native game runs through Proton; require a per-game mapping.
pub fn read_optiscaler_runtime(home: &Path, target: &GameTarget) -> super::optiscaler::RuntimeInfo {
    use super::optiscaler::RuntimeInfo;
    let mut info = RuntimeInfo::default();
    let mut prefixes = Vec::new();
    let mut selected_tool = None;
    let mut steam_compat_data = None;
    if let Some(app_id) = target.steam_app_id.as_deref() {
        if app_id.is_empty() || !app_id.bytes().all(|b| b.is_ascii_digit()) {
            info.description = "Identificador Steam inválido.".into();
            return info;
        }
        let roots = match steam_root_for_target(home, target) {
            Ok(root) => vec![root],
            Err(error) => {
                info.description = error;
                return info;
            }
        };
        for steam in &roots {
            let Ok(text) = fs::read_to_string(steam.join("config/config.vdf")) else {
                continue;
            };
            let Ok(mut config) = parse_vdf(&text) else {
                continue;
            };
            let Some(mapping) = object_at_mut(
                &mut config,
                &[
                    "InstallConfigStore",
                    "Software",
                    "Valve",
                    "Steam",
                    "CompatToolMapping",
                ],
            ) else {
                continue;
            };
            let Some((_, VdfValue::Object(fields))) = mapping.iter().find(|(key, _)| key == app_id)
            else {
                info.description = "Sem ferramenta de compatibilidade confirmada para este jogo. O padrão global também pode iniciar jogos nativos. Selecione explicitamente um Proton com integração OptiScaler nas propriedades do jogo na Steam e reabra os detalhes.".into();
                continue;
            };
            let name = fields
                .iter()
                .find_map(|(key, value)| match (key.as_str(), value) {
                    ("name", VdfValue::Scalar(value)) => Some(value.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            if name.is_empty() || name.to_ascii_lowercase().contains("steamlinuxruntime") {
                info.description = "Este jogo usa execução nativa ou Steam Linux Runtime; a integração Proton OptiScaler não se aplica.".into();
                return info;
            }
            let mut libraries = vec![steam.clone()];
            if let Ok(text) = fs::read_to_string(steam.join("steamapps/libraryfolders.vdf"))
                && let Ok(mut vdf) = parse_vdf(&text)
                && let Some(folders) = object_at_mut(&mut vdf, &["libraryfolders"])
            {
                for (_, item) in folders {
                    if let VdfValue::Object(fields) = item {
                        for (key, value) in fields {
                            if let ("path", VdfValue::Scalar(path)) = (key.as_str(), value) {
                                libraries.push(PathBuf::from(path.as_str()));
                            }
                        }
                    }
                }
            }
            for library in &libraries {
                let compat_data = library.join(format!("steamapps/compatdata/{app_id}"));
                prefixes.push(compat_data.join("pfx"));
                if steam_compat_data.is_none() {
                    steam_compat_data = Some(compat_data);
                }
            }
            // Prefer the existing prefix's library when Steam has already
            // created it; otherwise prepare the default library on first run.
            let library_with_game = libraries.iter().find(|library| {
                library
                    .join(format!("steamapps/appmanifest_{app_id}.acf"))
                    .is_file()
            });
            steam_compat_data = prefixes
                .iter()
                .find(|prefix| prefix.is_dir())
                .and_then(|prefix| prefix.parent().map(PathBuf::from))
                .or_else(|| {
                    libraries
                        .iter()
                        .map(|library| library.join(format!("steamapps/compatdata/{app_id}")))
                        .find(|path| path.is_dir())
                })
                .or_else(|| {
                    library_with_game
                        .map(|library| library.join(format!("steamapps/compatdata/{app_id}")))
                })
                .or(steam_compat_data);
            let dirs = std::iter::once(steam.join("compatibilitytools.d")).chain(
                libraries
                    .iter()
                    .map(|library| library.join("steamapps/common")),
            );
            for directory in dirs {
                let Ok(entries) = fs::read_dir(directory) else {
                    continue;
                };
                for entry in entries.filter_map(Result::ok).take(2048) {
                    let directory = entry.path();
                    let Ok(text) = fs::read_to_string(directory.join("compatibilitytool.vdf"))
                    else {
                        continue;
                    };
                    let Ok(mut tool) = parse_vdf(&text) else {
                        continue;
                    };
                    if let Some(tools) =
                        object_at_mut(&mut tool, &["compatibilitytools", "compat_tools"])
                        && let Some((_, VdfValue::Object(fields))) =
                            tools.iter().find(|(key, _)| key == &name)
                    {
                        let install = fields
                            .iter()
                            .find_map(|(key, value)| match (key.as_str(), value) {
                                ("install_path", VdfValue::Scalar(path)) => Some(path.as_str()),
                                _ => None,
                            })
                            .unwrap_or(".");
                        selected_tool = Some((name.clone(), directory.join(install)));
                        break;
                    }
                }
                if selected_tool.is_some() {
                    break;
                }
            }
            if selected_tool.is_none() {
                info.description = format!(
                    "Ferramenta selecionada: {name}. Não foi possível ler seus arquivos para verificar a integração; Proton padrão não implementa estas variáveis."
                );
            }
            break;
        }
    } else if let Some(id) = target.heroic_id.as_deref() {
        if id.contains('/') || id.contains('\\') || id.contains("..") {
            info.description = "Identificador Heroic inválido.".into();
            return info;
        }
        for base in [
            home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic/GamesConfig"),
            home.join(".config/heroic/GamesConfig"),
        ] {
            let Ok(text) = fs::read_to_string(base.join(format!("{id}.json"))) else {
                continue;
            };
            let Ok(config) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let game = &config[id];
            let wine = &game["wineVersion"];
            if !wine["type"]
                .as_str()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains("proton")
            {
                info.description =
                    "Heroic: este perfil não usa uma ferramenta Proton confirmada.".into();
                break;
            }
            if let Some(bin) = wine["bin"].as_str() {
                let bin = PathBuf::from(bin);
                if let Some(dir) = bin.parent() {
                    selected_tool = Some((
                        wine["name"].as_str().unwrap_or("Proton Heroic").into(),
                        dir.to_owned(),
                    ));
                }
            }
            if let Some(prefix) = game["winePrefix"].as_str() {
                prefixes.extend([PathBuf::from(prefix), PathBuf::from(prefix).join("pfx")]);
            }
            break;
        }
    }
    if let Some((name, directory)) = selected_tool {
        if target.steam_app_id.is_some() {
            info.proton_tool_path = Some(directory.clone());
            info.compat_data_path = steam_compat_data;
        }
        let proton = fs::read_to_string(directory.join("proton")).unwrap_or_default();
        let integration =
            fs::read_to_string(directory.join("protonfixes/upscalers.py")).unwrap_or_default();
        info.supported = proton.contains("PROTON_USE_OPTISCALER")
            && integration.contains("PROTON_OPTISCALER_CONFIG");
        info.upgrade_supported = proton.contains("PROTON_FSR4_UPGRADE");
        info.ffx4_upgrade_supported =
            proton.contains("PROTON_FFX4_UPGRADE") && integration.contains("PROTON_FFX4_UPGRADE");
        info.description = if info.supported {
            format!(
                "{name}: integração OptiScaler confirmada nos arquivos da ferramenta. A injeção durante o jogo ainda precisa ser confirmada pelo menu/log do OptiScaler."
            )
        } else {
            format!(
                "{name}: suporte a PROTON_USE_OPTISCALER e PROTON_OPTISCALER_CONFIG não confirmado. Os controles de ativação estão bloqueados."
            )
        };
    }
    if info.description.is_empty() {
        info.description = "Não foi possível identificar a ferramenta efetiva do jogo. Reabra os detalhes depois de selecionar um Proton compatível no launcher; verifique também as permissões de leitura do Flatpak.".into();
    }
    for prefix in prefixes {
        for relative in [
            "drive_c/windows/system32/umu/OptiScaler.ini",
            "drive_c/windows/system32/OptiScaler.ini",
        ] {
            info.read_ini(&prefix.join(relative));
            if info.ini_path.is_some() {
                return info;
            }
        }
    }
    info
}

#[cfg(test)]
mod optiscaler_runtime_tests {
    use super::*;
    #[test]
    fn checks_the_selected_tool_not_its_display_name() {
        let home = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/optiscaler/home");
        let target = |id: &str| GameTarget {
            title: "Fixture".into(),
            steam_app_id: Some(id.into()),
            steam_root: None,
            heroic_id: None,
            steam_shortcut: false,
            steam_shortcut_user: None,
        };
        let supported = read_optiscaler_runtime(&home, &target("42"));
        assert!(supported.supported);
        assert!(supported.upgrade_supported);
        assert_eq!(
            supported
                .ini
                .get("Upscalers.Dx12Upscaler")
                .map(String::as_str),
            Some("dlss")
        );
        assert!(!read_optiscaler_runtime(&home, &target("43")).supported);
        assert!(!read_optiscaler_runtime(&home, &target("45")).supported);
        assert!(!read_optiscaler_runtime(&home, &target("49")).supported);
    }
    #[test]
    fn quotes_custom_values_without_executing_shell_syntax() {
        let value = "Custom.Label=player's choice;Menu.Scale=1.75";
        let merged = merge_environment(
            "%command%",
            &[("PROTON_OPTISCALER_CONFIG".into(), value.into())],
        );
        assert!(
            shell_tokens(&merged)
                .iter()
                .any(|(_, _, word)| word == &format!("PROTON_OPTISCALER_CONFIG={value}"))
        );
    }
}
