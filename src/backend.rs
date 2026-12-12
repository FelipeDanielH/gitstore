use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Repo {
    pub id: u64,
    pub name: String,
    pub owner: Account,
    pub private: bool,
    pub description: Option<String>,
    pub language: Option<String>,
    pub default_branch: String,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub archived: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Account {
    pub login: String,
}

impl Repo {
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner.login, self.name)
    }

    pub fn url(&self) -> String {
        format!("https://github.com/{}", self.full_name())
    }

    pub fn default_path(&self, library: &Path) -> PathBuf {
        library.join(&self.owner.login).join(&self.name)
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Local {
    pub folder: String,
    pub manifest: String,
    pub targets: Vec<Target>,
    pub selected: usize,
    pub executable: String,
    pub console: bool,
    pub built_revision: Option<String>,
    pub approved_recipe: Option<String>,
    pub prepared_recipe: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Target {
    pub package: String,
    pub name: String,
}

impl Target {
    pub fn label(&self) -> String {
        format!("{} / {}", self.package, self.name)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub library: String,
    pub cargo: String,
    pub account: String,
    pub repos: Vec<Repo>,
    pub local: BTreeMap<u64, Local>,
    pub update_channel: crate::updates::Channel,
}

impl Default for Settings {
    fn default() -> Self {
        let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_default();
        let cargo = option_env!("GITSTORE_DEFAULT_CARGO")
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| {
                let p = home.join(".cargo").join("bin").join(if cfg!(windows) {
                    "cargo.exe"
                } else {
                    "cargo"
                });
                p.is_file().then_some(p)
            })
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "cargo".into());
        Self {
            library: home.join("Gitstore").to_string_lossy().into_owned(),
            cargo,
            account: String::new(),
            repos: Vec::new(),
            local: BTreeMap::new(),
            update_channel: crate::updates::Channel::default(),
        }
    }
}

pub fn state_path() -> PathBuf {
    if cfg!(windows) {
        env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir)
            .join("Gitstore")
            .join("library.json")
    } else {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|path| PathBuf::from(path).join(".local/share")))
            .unwrap_or_else(env::temp_dir)
            .join("gitstore")
            .join("library.json")
    }
}

impl Settings {
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(bytes) => decode(&bytes),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if cfg!(windows) && path == state_path() {
                    if let Some(legacy) = path.parent().and_then(Path::parent) {
                        if let Ok(bytes) = fs::read(legacy.join("Rustore/library.json")) {
                            let mut settings: Self = decode(&bytes)?;
                            let current = Self::default().library;
                            if Path::new(&settings.library)
                                == Path::new(&current).with_file_name("Rustore")
                            {
                                settings.library = current;
                            }
                            return Ok(settings);
                        }
                    }
                }
                Ok(Self::default())
            }
            Err(err) => Err(err.to_string()),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let folder = path.parent().ok_or("Ruta de configuración inválida")?;
        fs::create_dir_all(folder).map_err(|err| err.to_string())?;
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        let bytes = serde_json::to_vec_pretty(self).map_err(|err| err.to_string())?;
        fs::write(&temporary, bytes).map_err(|err| err.to_string())?;
        fs::rename(temporary, path).map_err(|err| err.to_string())
    }

    pub fn folder(&self, repo: &Repo) -> PathBuf {
        match self
            .local
            .get(&repo.id)
            .filter(|local| !local.folder.is_empty())
        {
            Some(local) => PathBuf::from(&local.folder),
            None => repo.default_path(Path::new(&self.library)),
        }
    }
}

fn decode<T: DeserializeOwned>(data: &[u8]) -> Result<T> {
    serde_json::from_slice(data).map_err(|err| format!("Respuesta inválida: {err}"))
}

pub(crate) fn background(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command.stdin(Stdio::null());
    command
}

fn output(command: &mut Command) -> Result<Output> {
    command.output().map_err(|err| {
        format!(
            "No se pudo iniciar {}: {err}",
            command.get_program().to_string_lossy()
        )
    })
}

pub(crate) fn checked(command: &mut Command) -> Result<Vec<u8>> {
    let result = output(command)?;
    if result.status.success() {
        return Ok(result.stdout);
    }
    let detail = String::from_utf8_lossy(&result.stderr);
    let fallback = String::from_utf8_lossy(&result.stdout);
    let message = if detail.trim().is_empty() {
        fallback.trim()
    } else {
        detail.trim()
    };
    Err(format!(
        "{} ({})\n{message}",
        command.get_program().to_string_lossy(),
        result.status
    ))
}

fn gh() -> Command {
    let mut command = background("gh");
    command.env("GH_PROMPT_DISABLED", "1");
    command
}

pub fn catalog() -> Result<(Account, Vec<Repo>)> {
    let account: Account = decode(&checked(gh().args([
        "api",
        "--hostname",
        "github.com",
        "user",
    ]))?)?;
    let pages: Vec<Vec<Repo>> = decode(&checked(gh().args([
        "api",
        "--hostname",
        "github.com",
        "--paginate",
        "--slurp",
        "user/repos?affiliation=owner&visibility=all&per_page=100&sort=pushed",
    ]))?)?;
    let mut repos: Vec<_> = pages
        .into_iter()
        .flatten()
        .filter(|repo| repo.owner.login.eq_ignore_ascii_case(&account.login) && valid_repo(repo))
        .collect();
    repos.sort_by_key(|repo| repo.name.to_ascii_lowercase());
    repos.dedup_by_key(|repo| repo.id);
    Ok((account, repos))
}

pub fn login() -> Result<()> {
    let mut command = Command::new("gh");
    command.args([
        "auth",
        "login",
        "--hostname",
        "github.com",
        "--web",
        "--git-protocol",
        "https",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0000_0010); // CREATE_NEW_CONSOLE
    }
    let status = command
        .status()
        .map_err(|err| format!("No se pudo iniciar GitHub CLI: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("El inicio de sesión terminó con {status}."))
    }
}

fn valid_repo(repo: &Repo) -> bool {
    let name = &repo.name;
    !repo.owner.login.is_empty()
        && repo
            .owner
            .login
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        && !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn git() -> Command {
    let mut command = background("git");
    command.args([
        "-c",
        "credential.helper=",
        "-c",
        "credential.https://github.com.helper=!gh auth git-credential",
    ]);
    command.env("GIT_TERMINAL_PROMPT", "0");
    command
}

fn git_at(folder: &Path) -> Command {
    let mut command = git();
    command.arg("-C").arg(folder);
    command
}

fn git_text(folder: &Path, args: &[&str]) -> Result<String> {
    checked(git_at(folder).args(args))
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
}

fn remote_matches(remote: &str, repo: &Repo) -> bool {
    [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .filter_map(|prefix| remote.strip_prefix(prefix))
    .any(|path| {
        path.trim_end_matches('/')
            .strip_suffix(".git")
            .unwrap_or(path.trim_end_matches('/'))
            .eq_ignore_ascii_case(&repo.full_name())
    })
}

pub fn link(repo: &Repo, folder: &Path) -> Result<PathBuf> {
    let folder = folder
        .canonicalize()
        .map_err(|err| format!("Carpeta inaccesible: {err}"))?;
    let top = git_text(&folder, &["rev-parse", "--show-toplevel"])?;
    if Path::new(&top).canonicalize().ok().as_ref() != Some(&folder) {
        return Err("Selecciona la raíz del clon.".into());
    }
    let remote = git_text(&folder, &["config", "--get", "remote.origin.url"])?;
    if !remote_matches(&remote, repo) {
        return Err(format!(
            "El remoto origin debe corresponder a {}.",
            repo.full_name()
        ));
    }
    // Keep the original display path so Windows Explorer receives a conventional path.
    Ok(folder)
}

pub fn clone_repo(repo: &Repo, folder: &Path) -> Result<()> {
    if !valid_repo(repo) || !folder.is_absolute() {
        return Err("El nombre del repositorio o la ruta de destino es inválido.".into());
    }
    if folder.try_exists().map_err(|err| err.to_string())? {
        return Err("La carpeta ya existe. Vincúlala si ya contiene este repositorio.".into());
    }
    let parent = folder.parent().ok_or("Ruta de destino inválida")?;
    fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    checked(
        git()
            .args(["clone", "--"])
            .arg(format!("{}.git", repo.url()))
            .arg(folder),
    )?;
    link(repo, folder)?;
    Ok(())
}

pub fn revision(folder: &Path) -> Result<String> {
    git_text(folder, &["rev-parse", "HEAD"])
}

pub fn has_changes(folder: &Path) -> Result<bool> {
    git_text(
        folder,
        &["status", "--porcelain=v1", "--untracked-files=normal"],
    )
    .map(|status| !status.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyStatus {
    Current,
    Update,
    Dirty,
    OtherBranch,
}

pub fn copy_status(repo: &Repo, folder: &Path) -> Result<CopyStatus> {
    link(repo, folder)?;
    if git_text(folder, &["branch", "--show-current"])? != repo.default_branch {
        return Ok(CopyStatus::OtherBranch);
    }
    if !git_text(
        folder,
        &["status", "--porcelain=v1", "--untracked-files=normal"],
    )?
    .is_empty()
    {
        return Ok(CopyStatus::Dirty);
    }
    let endpoint = format!("repos/{}/commits?per_page=1", repo.full_name());
    let bytes = checked(gh().args([
        "api",
        "--hostname",
        "github.com",
        &endpoint,
        "--jq",
        ".[0].sha",
    ]))?;
    let tip = String::from_utf8_lossy(&bytes);
    let tip = tip.trim();
    if !matches!(tip.len(), 40 | 64) || !tip.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("GitHub no devolvió una revisión válida.".into());
    }
    if revision(folder)? == tip
        || output(git_at(folder).args(["merge-base", "--is-ancestor", tip, "HEAD"]))?
            .status
            .success()
    {
        Ok(CopyStatus::Current)
    } else {
        Ok(CopyStatus::Update)
    }
}

pub struct Readme {
    pub text: String,
    pub local: bool,
}

pub fn readme(repo: &Repo, folder: &Path, signed_in: bool) -> Result<Option<Readme>> {
    let remote = if signed_in {
        let endpoint = format!("repos/{}/readme", repo.full_name());
        match checked(gh().args([
            "api",
            "--hostname",
            "github.com",
            &endpoint,
            "-H",
            "Accept: application/vnd.github.raw+json",
        ])) {
            Ok(bytes) => {
                return Ok(Some(Readme {
                    text: readme_text(&bytes),
                    local: false,
                }));
            }
            Err(err) if err.contains("HTTP 404") => Ok(None),
            Err(err) => Err(err),
        }
    } else {
        Err("Inicia sesión para consultar el README de GitHub.".into())
    };
    if folder.join(".git").exists() {
        for directory in [".github", "", "docs"] {
            for name in ["README.md", "README.markdown", "README", "README.txt"] {
                let file = folder.join(directory).join(name);
                if let Ok(bytes) = fs::read(file) {
                    return Ok(Some(Readme {
                        text: readme_text(&bytes),
                        local: true,
                    }));
                }
            }
        }
    }
    remote
}

#[cfg(windows)]
pub fn github_readme_html(repo: &Repo) -> Result<String> {
    let endpoint = format!("repos/{}/readme", repo.full_name());
    let raw = checked(gh().args([
        "api",
        "--hostname",
        "github.com",
        &endpoint,
        "-H",
        "Accept: application/vnd.github.html+json",
    ]))?;
    String::from_utf8(raw).map_err(|err| err.to_string())
}

fn readme_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    const MAX_BYTES: usize = 256 * 1024;
    if text.len() > MAX_BYTES {
        format!(
            "{}\n\n… El resto está disponible en GitHub.",
            &text[..text.floor_char_boundary(MAX_BYTES)]
        )
    } else {
        text.into()
    }
}

pub fn readme_link(repo: &Repo, target: &str) -> Option<String> {
    let target = target.trim();
    if target.starts_with("https://") || target.starts_with("http://") {
        Some(target.into())
    } else if target.starts_with("//")
        || target.contains([':', '\\'])
        || target.is_empty()
        || target.chars().any(char::is_control)
    {
        None
    } else if target.starts_with('#') {
        Some(format!("{}{target}", repo.url()))
    } else if target.starts_with('/') {
        Some(format!("https://github.com{target}"))
    } else {
        Some(format!("{}/blob/HEAD/{target}", repo.url()))
    }
}

pub fn update(repo: &Repo, folder: &Path) -> Result<String> {
    link(repo, folder)?;
    if !git_text(
        folder,
        &["status", "--porcelain=v1", "--untracked-files=normal"],
    )?
    .is_empty()
    {
        return Err("Hay cambios locales. Guárdalos en Git antes de actualizar.".into());
    }
    let branch = git_text(folder, &["branch", "--show-current"])?;
    if branch != repo.default_branch {
        return Err(format!(
            "Abre la rama principal «{}» en este clon antes de actualizar.",
            repo.default_branch
        ));
    }
    let before = revision(folder)?;
    let remote = format!("{}.git", repo.url());
    let reference = format!("refs/heads/{}", repo.default_branch);
    checked(git_at(folder).args(["fetch", "--", &remote, &reference]))?;
    let reference = git_text(folder, &["rev-parse", "FETCH_HEAD"])?;
    if before == reference {
        return Ok("Ya tienes la última revisión.".into());
    }
    if output(git_at(folder).args(["merge-base", "--is-ancestor", &reference, &before]))?
        .status
        .success()
    {
        return Ok(
            "Tu rama local ya contiene la revisión remota y tiene commits adicionales.".into(),
        );
    }
    checked(git_at(folder).args(["merge", "--ff-only", "--no-edit", "FETCH_HEAD"]))?;
    Ok("Repositorio actualizado. Puedes recompilar para incorporar los cambios.".into())
}

fn manifest(folder: &Path, entry: &str) -> Result<PathBuf> {
    let value = if entry.trim().is_empty() {
        Path::new("Cargo.toml")
    } else {
        Path::new(entry.trim())
    };
    let path = folder
        .join(value)
        .canonicalize()
        .map_err(|_| "No se encontró el manifiesto. Indica la ruta relativa a Cargo.toml.")?;
    let root = folder.canonicalize().map_err(|err| err.to_string())?;
    if value.is_absolute()
        || !path.starts_with(root)
        || path.file_name().is_none_or(|name| name != "Cargo.toml")
    {
        return Err("Usa un Cargo.toml dentro del repositorio.".into());
    }
    Ok(path)
}

pub(crate) fn cargo(tool: &str, folder: &Path) -> Command {
    let mut command = background(tool);
    command
        .current_dir(folder)
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN");
    if option_env!("GITSTORE_DEFAULT_CARGO").is_some_and(|default| default == tool)
        && env::var_os("CARGO_HOME").is_none()
    {
        if let Some(path) = option_env!("GITSTORE_DEFAULT_CARGO_HOME") {
            command.env("CARGO_HOME", path);
        }
    }
    if let Some(bin) = Path::new(tool).parent().filter(|p| p.is_absolute()) {
        let current = env::var_os("PATH").unwrap_or_default();
        if let Ok(path) =
            env::join_paths(std::iter::once(bin.to_owned()).chain(env::split_paths(&current)))
        {
            command.env("PATH", path);
        }
    }
    command
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}
#[derive(Deserialize)]
struct Package {
    name: String,
    targets: Vec<CargoTarget>,
}
#[derive(Deserialize)]
struct CargoTarget {
    name: String,
    kind: Vec<String>,
}

pub fn targets(tool: &str, folder: &Path, entry: &str) -> Result<Vec<Target>> {
    let manifest = manifest(folder, entry)?;
    let bytes = checked(
        cargo(tool, manifest.parent().unwrap_or(folder))
            .args([
                "metadata",
                "--no-deps",
                "--format-version",
                "1",
                "--manifest-path",
            ])
            .arg(&manifest),
    )?;
    let metadata: Metadata = decode(&bytes)?;
    Ok(metadata
        .packages
        .into_iter()
        .flat_map(|package| {
            package
                .targets
                .into_iter()
                .filter(|target| target.kind.iter().any(|kind| kind == "bin"))
                .map(move |target| Target {
                    package: package.name.clone(),
                    name: target.name,
                })
        })
        .collect())
}

fn artifact(data: &[u8], target: &Target) -> (Option<PathBuf>, Vec<String>) {
    let mut executable = None;
    let mut diagnostics = Vec::new();
    for line in data.split(|byte| *byte == b'\n') {
        let Ok(item) = serde_json::from_slice::<serde_json::Value>(line) else {
            continue;
        };
        match item["reason"].as_str() {
            Some("compiler-artifact")
                if item["target"]["name"].as_str() == Some(&target.name)
                    && item["target"]["kind"]
                        .as_array()
                        .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin")) =>
            {
                if let Some(path) = item["executable"].as_str() {
                    executable = Some(PathBuf::from(path));
                }
            }
            Some("compiler-message") => {
                if let Some(message) = item["message"]["rendered"].as_str() {
                    diagnostics.push(message.to_owned());
                }
            }
            _ => {}
        }
    }
    (executable, diagnostics)
}

pub fn build(
    tool: &str,
    folder: &Path,
    entry: &str,
    target: &Target,
    release: bool,
) -> Result<(PathBuf, String)> {
    let manifest = manifest(folder, entry)?;
    let mut command = cargo(tool, manifest.parent().unwrap_or(folder));
    command
        .args(["build", "--message-format=json", "--manifest-path"])
        .arg(&manifest)
        .args(["--package", &target.package, "--bin", &target.name]);
    if release {
        command.arg("--release");
    }
    let result = output(&mut command)?;
    let (executable, diagnostics) = artifact(&result.stdout, target);
    let mut log = String::from_utf8_lossy(&result.stderr).into_owned();
    for message in diagnostics {
        log.push_str(&message);
    }
    if !result.status.success() {
        return Err(format!("La compilación falló ({})\n{log}", result.status));
    }
    let path = executable
        .filter(|path| path.is_file())
        .ok_or("Cargo no informó un ejecutable local.")?;
    Ok((path, log))
}

pub fn run(folder: &Path, executable: &str, console: bool) -> Result<()> {
    let entry = Path::new(executable.trim());
    let path = folder
        .join(entry)
        .canonicalize()
        .map_err(|err| format!("Ejecutable no disponible: {err}"))?;
    if !path.is_file()
        || (cfg!(windows)
            && !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
    {
        return Err("Selecciona un ejecutable de este sistema.".into());
    }
    let mut command = Command::new(&path);
    command
        .current_dir(folder)
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN");
    #[cfg(windows)]
    if console {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0000_0010);
    }
    #[cfg(not(windows))]
    let _ = console;
    let mut child = command
        .spawn()
        .map_err(|err| format!("No se pudo abrir {}: {err}", path.display()))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn open_folder(folder: &Path) -> Result<()> {
    Command::new(if cfg!(windows) {
        "explorer.exe"
    } else {
        "xdg-open"
    })
    .arg(folder)
    .spawn()
    .map_err(|err| err.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_only_the_expected_remote() {
        let repo = Repo {
            id: 1,
            name: "tutoriales-rust".into(),
            owner: Account {
                login: "FelipeDanielH".into(),
            },
            private: true,
            language: None,
            description: None,
            default_branch: "main".into(),
            archived: false,
            topics: vec![],
        };
        assert!(remote_matches(
            "git@github.com:felipedanielh/tutoriales-rust.git",
            &repo
        ));
        assert!(!remote_matches(
            "https://github.com/otro/tutoriales-rust",
            &repo
        ));
        assert!(!remote_matches(
            "https://github.com.ejemplo.com/FelipeDanielH/tutoriales-rust",
            &repo
        ));
    }

    #[test]
    fn selects_only_the_requested_binary_artifact() {
        let messages = br#"{"reason":"compiler-artifact","target":{"name":"other","kind":["bin"]},"executable":"other.exe"}
{"reason":"compiler-artifact","target":{"name":"demo","kind":["bin"]},"executable":"C:/somewhere/demo.exe"}"#;
        let target = Target {
            package: "app".into(),
            name: "demo".into(),
        };
        assert_eq!(
            artifact(messages, &target).0,
            Some(PathBuf::from("C:/somewhere/demo.exe"))
        );
    }

    #[test]
    #[ignore = "requires GitHub CLI sign-in and a private test repository"]
    fn live_catalog_clone_update_build_and_run() {
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        let name = env::var("RUSTORE_SMOKE_REPO").expect("set a private repository name");
        let (account, repos) = catalog().unwrap();
        assert!(repos.iter().all(|repo| repo.owner.login == account.login));
        assert!(repos.iter().any(|repo| !repo.private));
        let repo = repos
            .iter()
            .find(|repo| repo.name == name && repo.private)
            .expect("private repository should appear in catalogue");

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("rustore-smoke-{}-{stamp}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let clone = root.join("private");
        clone_repo(repo, &clone).unwrap();
        let revision_before = revision(&clone).unwrap();
        assert_eq!(copy_status(repo, &clone).unwrap(), CopyStatus::Current);
        let remote_readme = readme(repo, &clone, true).unwrap().unwrap();
        assert!(!remote_readme.local && !remote_readme.text.trim().is_empty());
        assert!(readme(repo, &clone, false).unwrap().unwrap().local);
        update(repo, &clone).unwrap();
        assert_eq!(revision(&clone).unwrap(), revision_before);
        fs::write(clone.join("rustore-smoke-local-edit"), "keep").unwrap();
        assert_eq!(copy_status(repo, &clone).unwrap(), CopyStatus::Dirty);
        assert!(
            update(repo, &clone)
                .unwrap_err()
                .contains("cambios locales")
        );
        assert_eq!(
            fs::read_to_string(clone.join("rustore-smoke-local-edit")).unwrap(),
            "keep"
        );

        let sample = root.join("Desktop sample");
        fs::create_dir_all(sample.join("src")).unwrap();
        fs::write(
            sample.join("Cargo.toml"),
            "[package]\nname = \"rustore-smoke\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(
            sample.join("src/main.rs"),
            r#"fn main() { std::fs::write("ran.txt", "ok").unwrap(); }"#,
        )
        .unwrap();
        let tool = Settings::default().cargo;
        let bins = targets(&tool, &sample, "").unwrap();
        assert_eq!(bins.len(), 1);
        let (path, _) = build(&tool, &sample, "", &bins[0], false).unwrap();
        run(&sample, path.to_str().unwrap(), false).unwrap();
        for _ in 0..40 {
            if sample.join("ran.txt").is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(fs::read_to_string(sample.join("ran.txt")).unwrap(), "ok");
        let state = root.join("state").join("test.json");
        let mut settings = Settings::default();
        settings.save(&state).unwrap();
        settings.account = account.login.clone();
        settings.save(&state).unwrap();
        assert_eq!(Settings::load(&state).unwrap().account, account.login);
        fs::remove_dir_all(&root).unwrap();
    }
}
