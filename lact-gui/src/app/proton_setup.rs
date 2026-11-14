//! Per-game Proton download and Steam compatibility-tool selection.

use serde::Deserialize;
use sha2::{Digest, Sha512};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    process::Command,
    time::Duration,
};

const MAX_ARCHIVE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_RELEASE_CATALOG_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtonProvider {
    Ge,
    CachyOs,
    Em,
    Wineland,
    Rtsp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtonVariant {
    X86_64,
    X86_64V3,
}

impl ProtonVariant {
    pub const ALL: [Self; 2] = [Self::X86_64, Self::X86_64V3];

    pub fn label(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64 (padrão)",
            Self::X86_64V3 => "x86_64_v3 (AVX2)",
        }
    }

    pub fn from_index(index: u32) -> Self {
        Self::ALL
            .get(index as usize)
            .copied()
            .unwrap_or(Self::X86_64)
    }
}

impl ProtonProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ge => "Proton-GE",
            Self::CachyOs => "Proton-CachyOS",
            Self::Em => "Proton-EM",
            Self::Wineland => "Proton-Wineland",
            Self::Rtsp => "Proton-RTSP",
        }
    }

    pub const ALL: [Self; 5] = [
        Self::CachyOs,
        Self::Ge,
        Self::Wineland,
        Self::Em,
        Self::Rtsp,
    ];

    pub fn from_index(index: u32) -> Self {
        Self::ALL
            .get(index as usize)
            .copied()
            .unwrap_or(Self::CachyOs)
    }

    pub fn optiscaler_badge(self) -> &'static str {
        match self {
            Self::CachyOs => "OptiScaler integrado*",
            Self::Wineland => "Compatibilidade não confirmada",
            Self::Ge => "OptiScaler não documentado",
            Self::Em | Self::Rtsp => "Sem integração OptiScaler confirmada",
        }
    }

    fn api_releases_url(self) -> &'static str {
        match self {
            Self::Ge => "https://api.github.com/repos/GloriousEggroll/proton-ge-custom/releases",
            Self::CachyOs => "https://api.github.com/repos/CachyOS/proton-cachyos/releases",
            Self::Em => "https://api.github.com/repos/Etaash-mathamsetty/Proton/releases",
            Self::Wineland => "https://api.github.com/repos/nanomatters/proton-salkim/releases",
            Self::Rtsp => "https://api.github.com/repos/SpookySkeletons/proton-rtsp/releases",
        }
    }

    fn matches_asset(self, name: &str) -> bool {
        self.matches_variant_asset(name, ProtonVariant::X86_64)
    }

    fn matches_variant_asset(self, name: &str, variant: ProtonVariant) -> bool {
        if variant == ProtonVariant::X86_64V3 && self != Self::CachyOs {
            return false;
        }
        match self {
            Self::Ge => name.starts_with("GE-Proton") && name.ends_with("-x86_64.tar.gz"),
            Self::CachyOs => {
                let suffix = match variant {
                    ProtonVariant::X86_64 => "-slr-x86_64.tar.xz",
                    ProtonVariant::X86_64V3 => "-slr-x86_64_v3.tar.xz",
                };
                name.starts_with("proton-cachyos-")
                    && name.ends_with(suffix)
                    && name
                        .strip_prefix("proton-cachyos-")
                        .and_then(|name| name.strip_suffix(suffix))
                        .is_some_and(|version| !version.is_empty() && !version.contains('_'))
            }
            Self::Em => {
                name.starts_with("proton-EM-")
                    && name.ends_with(".tar.xz")
                    && !name.contains("aarch64")
                    && !name.contains("arm64")
            }
            Self::Wineland => {
                name.starts_with("proton-wineland-") && name.ends_with("-x86_64.tar.xz")
            }
            Self::Rtsp => {
                name.starts_with("proton-rtsp-")
                    && name.ends_with(".tar.gz")
                    && !name.contains("aarch64")
                    && !name.contains("arm64")
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<ReleaseAsset>,
}

#[derive(Clone, Debug, Deserialize)]
struct ReleaseAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60 * 60)))
        .build()
        .into()
}

fn read_github_json(agent: &ureq::Agent, url: &str, action: &str) -> Result<Vec<u8>, String> {
    agent
        .get(url)
        .header("User-Agent", "Adrenalina-Proton-Manager")
        .call()
        .map_err(|error| github_error(action, error))?
        .into_body()
        .with_config()
        .limit(MAX_RELEASE_CATALOG_BYTES as u64)
        .read_to_vec()
        .map_err(|error| format!("A resposta do catálogo Proton é inválida: {error}"))
}

pub(super) fn valid_release_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

/// Lists recent releases that have a supported x86_64 archive and checksum.
pub fn list_versions(provider: ProtonProvider) -> Result<Vec<String>, String> {
    let agent = http_agent();
    let url = format!("{}?per_page=100", provider.api_releases_url());
    let bytes = read_github_json(&agent, &url, "consultar versões")?;
    let releases: Vec<Release> = serde_json::from_slice(&bytes)
        .map_err(|error| format!("A lista de versões Proton é inválida: {error}"))?;
    Ok(releases
        .into_iter()
        .filter(|release| {
            valid_release_tag(&release.tag_name)
                && select_assets(provider, release, ProtonVariant::X86_64).is_some_and(
                    |(archive, _)| archive.size > 0 && archive.size <= MAX_ARCHIVE_BYTES,
                )
        })
        .map(|release| release.tag_name)
        .collect())
}

/// Resolves a release from the same catalog endpoint used by the version
/// dropdown. Some GitHub-compatible release feeds return 404 from
/// `/releases/tags/{tag}` even though the release is present in `/releases`;
/// looking it up in the catalog avoids making a listed version unusable.
fn release_by_tag(
    agent: &ureq::Agent,
    provider: ProtonProvider,
    version: &str,
    action: &str,
) -> Result<Release, String> {
    let url = format!("{}?per_page=100", provider.api_releases_url());
    let bytes = read_github_json(agent, &url, action)?;
    let releases: Vec<Release> = serde_json::from_slice(&bytes)
        .map_err(|error| format!("A lista de versões Proton é inválida: {error}"))?;
    releases
        .into_iter()
        .find(|release| release.tag_name == version)
        .ok_or_else(|| {
            format!(
                "A versão {version} não está mais no catálogo recente de {}. Atualize a lista e escolha outra versão.",
                provider.label()
            )
        })
}

/// Returns x86_64 variants published with a matching SHA-512 checksum.
/// V3 is shown only when requested in the UI; installation checks CPU support.
pub fn list_variants(
    provider: ProtonProvider,
    version: &str,
    show_v3: bool,
) -> Result<Vec<ProtonVariant>, String> {
    if !valid_release_tag(version) {
        return Err("A versão selecionada não tem um identificador válido.".into());
    }
    let agent = http_agent();
    let release = release_by_tag(&agent, provider, version, "consultar variações da versão")?;
    Ok(ProtonVariant::ALL
        .into_iter()
        .filter(|variant| *variant != ProtonVariant::X86_64V3 || show_v3)
        .filter(|variant| select_assets(provider, &release, *variant).is_some())
        .collect())
}

fn supports_x86_64_v3() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        let Ok(cpuinfo) = fs::read_to_string("/proc/cpuinfo") else {
            return false;
        };
        let Some(flags) = cpuinfo.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == "flags").then_some(value.trim())
        }) else {
            return false;
        };
        cpu_flags_support_v3(flags)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

fn cpu_flags_support_v3(flags: &str) -> bool {
    let flags = flags
        .split_whitespace()
        .collect::<std::collections::HashSet<_>>();
    // Linux reports AMD's LZCNT capability as ABM (Advanced Bit Manipulation).
    (flags.contains("lzcnt") || flags.contains("abm"))
        && [
            "avx", "avx2", "bmi1", "bmi2", "cx16", "f16c", "fma", "lahf_lm", "movbe", "popcnt",
            "sse4_1", "sse4_2", "ssse3", "xsave",
        ]
        .iter()
        .all(|feature| flags.contains(feature))
}

/// Downloads and installs a selected x86_64 release into the user's Steam
/// compatibilitytools.d directory, then assigns it to this game's AppID.
/// Caller must run this off the GTK main thread and ensure Steam is closed.
pub fn install_version_for_game(
    home: &Path,
    target: &super::mangohud_setup::GameTarget,
    provider: ProtonProvider,
    version: &str,
    variant: ProtonVariant,
    progress: &(dyn Fn(&str, Option<f64>) + Send + Sync),
) -> Result<String, String> {
    progress("Preparando a instalação…", None);
    let app_id = target
        .steam_app_id
        .as_deref()
        .ok_or("Este jogo não pertence à Steam.")?;
    if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Identificador Steam inválido.".into());
    }
    if std::env::consts::ARCH != "x86_64" {
        return Err(
            "Por enquanto, o download automático está disponível apenas para Linux x86_64.".into(),
        );
    }
    if !valid_release_tag(version) {
        return Err("A versão selecionada não tem um identificador válido.".into());
    }
    if variant == ProtonVariant::X86_64V3 && !supports_x86_64_v3() {
        return Err(
            "Esta variante Proton x86_64_v3 exige uma CPU compatível com AVX2; sua CPU não anuncia os recursos necessários.".into(),
        );
    }

    let steam_root = super::mangohud_setup::steam_root_for_target(home, target)?;
    progress("Consultando a versão escolhida…", None);
    let agent = http_agent();
    let release = release_by_tag(&agent, provider, version, "consultar a versão selecionada")?;
    let (asset, checksum_asset) = select_assets(provider, &release, variant).ok_or_else(|| {
        format!(
            "A versão {} não publicou um pacote x86_64 compatível para {}.",
            release.tag_name,
            provider.label()
        )
    })?;
    if asset.name.contains('/')
        || asset.name.contains('\\')
        || !asset
            .name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err("O catálogo retornou um nome de arquivo inesperado.".into());
    }
    if asset.size == 0 || asset.size > MAX_ARCHIVE_BYTES {
        return Err(format!(
            "O pacote {} tem um tamanho inesperado ({} MiB); download cancelado.",
            asset.name,
            asset.size / (1024 * 1024)
        ));
    }
    if !asset
        .browser_download_url
        .starts_with("https://github.com/")
    {
        return Err("O catálogo retornou um endereço de download inesperado.".into());
    }

    let install_root = steam_root.join("compatibilitytools.d");
    fs::create_dir_all(&install_root)
        .map_err(|error| format!("{}: {error}", install_root.display()))?;
    let required_space = asset.size.saturating_mul(6).max(2 * 1024 * 1024 * 1024);
    ensure_free_space(&install_root, required_space)?;
    let work_root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cache"))
        .join("ember-gpu/proton-installs");
    fs::create_dir_all(&work_root).map_err(|error| format!("{}: {error}", work_root.display()))?;
    let nonce = format!("{}-{}", std::process::id(), unique_suffix());
    let archive = work_root.join(format!("{nonce}-{}", asset.name));
    // Extração no ponto de montagem do destino evita EXDEV no Flatpak:
    // cache e Steam são expostos por bind mounts distintos.
    let staging = install_root.join(format!(".ember-gpu-{nonce}-unpacked"));
    fs::create_dir(&staging).map_err(|error| format!("{}: {error}", staging.display()))?;

    let result = (|| {
        progress("Baixando Proton…", Some(0.0));
        download_asset(&agent, &asset, &checksum_asset, &archive, progress)?;
        progress("Verificando o pacote e a assinatura SHA-512…", Some(1.0));
        let entries = list_archive(&archive)?;
        validate_archive_entries(&entries)?;
        progress("Extraindo arquivos do Proton…", None);
        extract_archive(&archive, &asset.name, &staging)?;

        let extracted = find_tool_directory(&staging)?;
        let tool_id = read_tool_id(&extracted)?;
        let directory_name = extracted
            .file_name()
            .ok_or("A pasta do Proton baixado não tem nome válido.")?;
        let destination = install_root.join(directory_name);
        if destination.exists() {
            if !destination.join("compatibilitytool.vdf").is_file() {
                return Err(format!(
                    "Já existe uma pasta incompleta em {}. Ela foi preservada; remova-a manualmente antes de tentar novamente.",
                    destination.display()
                ));
            }
            progress("Selecionando Proton nas propriedades do jogo…", None);
            super::mangohud_setup::select_steam_compat_tool(home, target, &tool_id)?;
            progress("Concluído", Some(1.0));
            return Ok(format!(
                "{} já estava instalado; foi selecionado para este jogo. Reinicie a Steam para carregá-lo.",
                release.tag_name
            ));
        }
        fs::rename(&extracted, &destination).map_err(|error| {
            format!(
                "Não foi possível instalar em {}: {error}",
                destination.display()
            )
        })?;
        progress("Selecionando Proton nas propriedades do jogo…", None);
        if let Err(error) = super::mangohud_setup::select_steam_compat_tool(home, target, &tool_id)
        {
            let _ = fs::remove_dir_all(&destination);
            return Err(error);
        }
        progress("Concluído", Some(1.0));
        Ok(format!(
            "{} instalado e selecionado para este jogo. Reinicie a Steam para carregá-lo.",
            release.tag_name
        ))
    })();

    let _ = fs::remove_file(&archive);
    let _ = fs::remove_dir_all(&staging);
    result
}

fn unique_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default()
}

fn download_asset(
    agent: &ureq::Agent,
    asset: &ReleaseAsset,
    checksum_asset: &ReleaseAsset,
    destination: &Path,
    progress: &(dyn Fn(&str, Option<f64>) + Send + Sync),
) -> Result<(), String> {
    let response = agent
        .get(&asset.browser_download_url)
        .header("User-Agent", "Adrenalina-Proton-Manager")
        .call()
        .map_err(|error| github_error(&format!("baixar {}", asset.name), error))?;
    let mut reader = response
        .into_body()
        .into_reader()
        .take(MAX_ARCHIVE_BYTES + 1);
    let mut output =
        File::create(destination).map_err(|error| format!("{}: {error}", destination.display()))?;
    let mut hasher = Sha512::new();
    let mut copied = 0u64;
    let mut last_reported = 0u32;
    let mut buffer = [0u8; 1024 * 1024];
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|error| format!("Falha durante o download: {error}"))?;
        if count == 0 {
            break;
        }
        copied = copied.saturating_add(count as u64);
        if copied > asset.size || copied > MAX_ARCHIVE_BYTES {
            return Err("O download ultrapassou o tamanho informado pelo catálogo.".into());
        }
        hasher.update(&buffer[..count]);
        io::Write::write_all(&mut output, &buffer[..count])
            .map_err(|error| format!("Não foi possível gravar o pacote: {error}"))?;
        let percent = ((copied.saturating_mul(100) / asset.size.max(1)).min(100)) as u32;
        if percent >= last_reported + 1 || copied == asset.size {
            last_reported = percent;
            progress(
                &format!(
                    "Baixando Proton… {percent}% ({:.0}/{:.0} MiB)",
                    copied as f64 / 1_048_576.0,
                    asset.size as f64 / 1_048_576.0
                ),
                Some(copied as f64 / asset.size.max(1) as f64),
            );
        }
    }
    if copied != asset.size {
        return Err(format!(
            "Download incompleto: esperado {} MiB, recebido {} MiB.",
            asset.size / (1024 * 1024),
            copied / (1024 * 1024)
        ));
    }
    progress("Verificando SHA-512 publicado pelo projeto…", None);
    let expected = download_sha512(agent, checksum_asset, &asset.name)?;
    let actual = hex_digest(&hasher.finalize());
    if !actual.eq_ignore_ascii_case(&expected) {
        return Err("A verificação SHA-512 do pacote falhou; o arquivo foi descartado.".into());
    }
    output
        .sync_all()
        .map_err(|error| format!("Não foi possível finalizar o pacote: {error}"))
}

fn select_assets<'a>(
    provider: ProtonProvider,
    release: &'a Release,
    variant: ProtonVariant,
) -> Option<(&'a ReleaseAsset, &'a ReleaseAsset)> {
    let mut matching = release
        .assets
        .iter()
        .filter(|asset| provider.matches_variant_asset(&asset.name, variant));
    let archive = matching.next()?;
    // Fail closed if a release publishes multiple conservative artifacts
    // rather than depending on the API's ordering.
    if matching.next().is_some() {
        return None;
    }
    // These projects publish a checksum for the archive stem, without the
    // compressed extension (for example GE-Proton11-11-x86_64.sha512sum).
    let stem = archive
        .name
        .strip_suffix(".tar.gz")
        .or_else(|| archive.name.strip_suffix(".tar.xz"))?;
    let checksum_name = format!("{stem}.sha512sum");
    let checksum = release
        .assets
        .iter()
        .find(|asset| asset.name == checksum_name)?;
    if checksum.size == 0
        || checksum.size > 64 * 1024
        || !checksum
            .browser_download_url
            .starts_with("https://github.com/")
    {
        return None;
    }
    Some((archive, checksum))
}

fn download_sha512(
    agent: &ureq::Agent,
    checksum_asset: &ReleaseAsset,
    archive_name: &str,
) -> Result<String, String> {
    let response = agent
        .get(&checksum_asset.browser_download_url)
        .header("User-Agent", "Adrenalina-Proton-Manager")
        .call()
        .map_err(|error| github_error("baixar a soma de verificação", error))?;
    let bytes = response
        .into_body()
        .with_config()
        .limit(64 * 1024)
        .read_to_vec()
        .map_err(|error| format!("A soma de verificação publicada é inválida: {error}"))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| "A soma de verificação publicada não é texto UTF-8 válido.")?;
    parse_sha512sum(text, archive_name)
        .ok_or_else(|| "A soma SHA-512 publicada não corresponde ao pacote Proton.".into())
}

fn github_error(action: &str, error: impl std::fmt::Display) -> String {
    let details = error.to_string();
    let lower = details.to_ascii_lowercase();
    if details.contains("403") || details.contains("429") || lower.contains("rate limit") {
        format!("O GitHub limitou as consultas; aguarde e tente novamente. ({action})")
    } else {
        format!("Falha ao {action}: {details}")
    }
}

fn ensure_free_space(path: &Path, required_bytes: u64) -> Result<(), String> {
    let output = Command::new("df")
        .arg("-Pk")
        .arg(path)
        .output()
        .map_err(|error| format!("Não foi possível verificar o espaço livre: {error}"))?;
    if !output.status.success() {
        return Err("Não foi possível verificar o espaço livre no disco de destino.".into());
    }
    let available_kib = String::from_utf8_lossy(&output.stdout)
        .lines()
        .last()
        .and_then(|line| line.split_whitespace().nth(3))
        .and_then(|field| field.parse::<u64>().ok())
        .ok_or("Não foi possível interpretar o espaço livre do disco de destino.")?;
    let available = available_kib.saturating_mul(1024);
    if available < required_bytes {
        return Err(format!(
            "Há {:.1} GiB livres no disco da Steam; libere mais espaço antes de instalar este Proton (estimativa: {:.1} GiB).",
            available as f64 / (1024.0 * 1024.0 * 1024.0),
            required_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
        ));
    }
    Ok(())
}

fn parse_sha512sum(text: &str, archive_name: &str) -> Option<String> {
    let mut matched = None;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(hash), Some(filename)) = (fields.next(), fields.next()) else {
            return None;
        };
        let filename = filename.trim_start_matches('*');
        if filename != archive_name
            || hash.len() != 128
            || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            continue;
        }
        if matched.replace(hash.to_ascii_lowercase()).is_some() {
            return None;
        }
    }
    matched
}

fn hex_digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut output, "{byte:02x}");
    }
    output
}

fn list_archive(archive: &Path) -> Result<Vec<String>, String> {
    let output = tar_command(archive, "-t")
        .output()
        .map_err(|error| format!("Não foi possível verificar o pacote Proton: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "O pacote baixado não é um arquivo TAR válido: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect())
}

fn validate_archive_entries(entries: &[String]) -> Result<(), String> {
    if entries.is_empty() {
        return Err("O pacote Proton está vazio.".into());
    }
    for entry in entries {
        let path = Path::new(entry);
        if path.is_absolute()
            || path
                .components()
                .any(|component| matches!(component, Component::ParentDir | Component::RootDir))
        {
            return Err("O pacote Proton contém um caminho inseguro.".into());
        }
    }
    Ok(())
}

fn tar_command(archive: &Path, mode: &str) -> Command {
    let mut command = Command::new("tar");
    if archive.extension().is_some_and(|ext| ext == "xz") {
        command.arg(format!("{mode}Jf"));
    } else {
        command.arg(format!("{mode}zf"));
    }
    command.arg(archive);
    command
}

fn extract_archive(archive: &Path, name: &str, destination: &Path) -> Result<(), String> {
    let mut command = tar_command(archive, "-x");
    let output = command
        .arg("--no-same-owner")
        .arg("--no-same-permissions")
        .arg("-C")
        .arg(destination)
        .output()
        .map_err(|error| format!("Não foi possível extrair o pacote Proton: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Falha ao extrair {}: {}",
            name,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn find_tool_directory(staging: &Path) -> Result<PathBuf, String> {
    for entry in fs::read_dir(staging).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        if path.is_dir() && path.join("compatibilitytool.vdf").is_file() {
            return Ok(path);
        }
    }
    Err("Não encontrei compatibilitytool.vdf no pacote. A instalação foi cancelada.".into())
}

fn read_tool_id(directory: &Path) -> Result<String, String> {
    let text = fs::read_to_string(directory.join("compatibilitytool.vdf"))
        .map_err(|error| format!("Não foi possível ler o identificador da ferramenta: {error}"))?;
    let root = super::mangohud_setup::parse_vdf_for_tool(&text)?;
    if root.is_empty()
        || root.contains('/')
        || root.contains('\\')
        || root.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err("O pacote contém um identificador de ferramenta inválido.".into());
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_amd_abm_alias_and_still_requires_all_v3_features() {
        let common =
            "avx avx2 bmi1 bmi2 cx16 f16c fma lahf_lm movbe popcnt sse4_1 sse4_2 ssse3 xsave";
        assert!(cpu_flags_support_v3(&format!("{common} abm")));
        assert!(cpu_flags_support_v3(&format!("{common} lzcnt")));
        assert!(!cpu_flags_support_v3(common));
        assert!(!cpu_flags_support_v3(&format!(
            "{} abm",
            common.replace("avx2", "")
        )));
        assert!(!cpu_flags_support_v3(&format!(
            "{} abm",
            common.replace("fma", "")
        )));
    }

    fn fixture(contents: &str) -> Release {
        serde_json::from_str(contents).expect("release fixture must be valid GitHub JSON")
    }

    #[test]
    fn selects_only_the_conservative_cachyos_x86_64_release_asset() {
        let release = fixture(include_str!(
            "../../../tests/fixtures/proton-cachyos-release.json"
        ));
        let (archive, checksum) =
            select_assets(ProtonProvider::CachyOs, &release, ProtonVariant::X86_64).unwrap();
        assert_eq!(
            archive.name,
            "proton-cachyos-11.0-20261015-slr-x86_64.tar.xz"
        );
        assert_eq!(
            checksum.name,
            "proton-cachyos-11.0-20261015-slr-x86_64.sha512sum"
        );
        let (v3_archive, _) =
            select_assets(ProtonProvider::CachyOs, &release, ProtonVariant::X86_64V3).unwrap();
        assert_eq!(
            v3_archive.name,
            "proton-cachyos-11.0-20261015-slr-x86_64_v3.tar.xz"
        );
        assert!(
            !ProtonProvider::CachyOs
                .matches_asset("proton-cachyos-11.0-20261015-slr-x86_64_llvm.tar.xz")
        );
        assert!(
            !ProtonProvider::CachyOs
                .matches_asset("proton-cachyos-11.0-20261015-slr-x86_64_steamrt4.tar.xz")
        );
    }

    #[test]
    fn selects_ge_archive_and_matching_checksum_from_real_release_shape() {
        let release = fixture(include_str!(
            "../../../tests/fixtures/proton-ge-release.json"
        ));
        let (archive, checksum) =
            select_assets(ProtonProvider::Ge, &release, ProtonVariant::X86_64).unwrap();
        assert_eq!(archive.name, "GE-Proton11-11-x86_64.tar.gz");
        assert_eq!(checksum.name, "GE-Proton11-11-x86_64.sha512sum");
        assert!(!ProtonProvider::Ge.matches_asset("GE-Proton11-11-aarch64.tar.gz"));
    }

    #[test]
    fn refuses_release_without_checksum_or_with_ambiguous_package() {
        let mut release = fixture(include_str!(
            "../../../tests/fixtures/proton-ge-release.json"
        ));
        release
            .assets
            .retain(|asset| !asset.name.ends_with(".sha512sum"));
        assert!(select_assets(ProtonProvider::Ge, &release, ProtonVariant::X86_64).is_none());

        let mut release = fixture(include_str!(
            "../../../tests/fixtures/proton-ge-release.json"
        ));
        let mut duplicate = release
            .assets
            .iter()
            .find(|asset| ProtonProvider::Ge.matches_asset(&asset.name))
            .unwrap()
            .clone();
        duplicate.name = "GE-Proton11-11-alt-x86_64.tar.gz".into();
        release.assets.push(duplicate);
        assert!(select_assets(ProtonProvider::Ge, &release, ProtonVariant::X86_64).is_none());
    }

    #[test]
    fn sha512sum_parser_requires_the_exact_archive_name_and_one_valid_hash() {
        let hash = "a".repeat(128);
        assert_eq!(
            parse_sha512sum(&format!("{hash}  proton.tar.xz\n"), "proton.tar.xz"),
            Some(hash.clone())
        );
        assert_eq!(
            parse_sha512sum(&format!("{hash} *proton.tar.xz\n"), "proton.tar.xz"),
            Some(hash)
        );
        assert!(parse_sha512sum("abcd  proton.tar.xz\n", "proton.tar.xz").is_none());
        assert!(
            parse_sha512sum(
                &format!("{}  other.tar.xz\n", "a".repeat(128)),
                "proton.tar.xz"
            )
            .is_none()
        );
    }
}
