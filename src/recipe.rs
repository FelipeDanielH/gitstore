//! The same prepare/build/run pipeline is used regardless of the project language.
use crate::backend::{self, Result};
use serde::Deserialize;
use std::{
    collections::hash_map::DefaultHasher,
    fs::{self, File},
    hash::{Hash, Hasher},
    io::{Read, Seek, SeekFrom, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream},
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub const NAME: &str = "gitstore.toml";

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    #[serde(default)]
    kind: Kind,
    notes: Option<String>,
    #[serde(default)]
    platforms: Vec<String>,
    #[serde(default)]
    requirements: Vec<Requirement>,
    #[serde(default)]
    pipeline: Pipeline,
    #[serde(default)]
    windows: Pipeline,
    #[serde(default)]
    linux: Pipeline,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    #[default]
    Application,
    Documentation,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Stage {
    Setup,
    Build,
    Run,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Platform {
    Windows,
    Linux,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub name: String,
    check: Vec<String>,
    stages: Vec<Stage>,
    #[serde(default)]
    platforms: Vec<Platform>,
}

impl Requirement {
    pub fn command(&self) -> String {
        command_line(&self.check)
    }

    pub fn stage_labels(&self) -> String {
        self.stages
            .iter()
            .map(|stage| match stage {
                Stage::Setup => "Preparación",
                Stage::Build => "Compilación",
                Stage::Run => "Ejecución",
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pipeline {
    directory: Option<String>,
    setup: Option<Vec<Vec<String>>>,
    build: Option<Vec<Vec<String>>>,
    run: Option<Vec<String>>,
    outputs: Option<Vec<String>>,
    browser_url: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Recipe {
    pub source: String,
    pub notes: Option<String>,
    requirements: Vec<Requirement>,
    directory: String,
    setup: Vec<Vec<String>>,
    build: Vec<Vec<String>>,
    run: Vec<String>,
    outputs: Vec<String>,
    browser: Option<(String, SocketAddr)>,
}

impl Recipe {
    pub fn load(folder: &Path) -> Result<Self> {
        let root = folder.canonicalize().map_err(|err| err.to_string())?;
        let path = inside(&root, NAME)?;
        let file = File::open(path).map_err(|err| err.to_string())?;
        if file.metadata().map_err(|err| err.to_string())?.len() > 65_536 {
            return Err("gitstore.toml excede 64 KiB.".into());
        }
        let mut source = String::new();
        file.take(65_537)
            .read_to_string(&mut source)
            .map_err(|err| err.to_string())?;
        Self::parse(source, std::env::consts::OS)
    }

    fn parse(source: String, platform: &str) -> Result<Self> {
        let manifest: Manifest =
            toml::from_str(&source).map_err(|err| format!("gitstore.toml: {err}"))?;
        if manifest.version != 1 {
            return Err(format!(
                "Versión de gitstore.toml no compatible: {}.",
                manifest.version
            ));
        }
        if manifest
            .platforms
            .iter()
            .any(|os| !matches!(os.as_str(), "windows" | "linux"))
        {
            return Err("Usa windows o linux en platforms.".into());
        }
        if !manifest.platforms.is_empty() && !manifest.platforms.iter().any(|os| os == platform) {
            return Err(format!(
                "Este proyecto declara soporte para {}.",
                manifest.platforms.join(" y ")
            ));
        }
        let common = manifest.pipeline;
        let (platform, platform_id) = match platform {
            "windows" => (manifest.windows, Platform::Windows),
            "linux" => (manifest.linux, Platform::Linux),
            _ => return Err("Gitstore admite recetas en Windows y Linux.".into()),
        };
        let directory = platform
            .directory
            .or(common.directory)
            .unwrap_or_else(|| ".".into());
        let setup = platform.setup.or(common.setup).unwrap_or_default();
        let build = platform.build.or(common.build).unwrap_or_default();
        let run = platform.run.or(common.run);
        let outputs = platform.outputs.or(common.outputs).unwrap_or_default();
        if !relative(&directory) || outputs.iter().any(|path| !relative(path)) {
            return Err(
                "El directorio y los resultados deben ser rutas relativas dentro del proyecto."
                    .into(),
            );
        }
        for requirement in &manifest.requirements {
            if requirement.name.trim().is_empty() || requirement.stages.is_empty() {
                return Err("Cada requisito necesita un nombre y al menos una etapa.".into());
            }
            validate_command(&requirement.check)
                .map_err(|err| format!("Requisito {}: {err}", requirement.name))?;
        }
        for args in setup.iter().chain(&build).chain(&run) {
            validate_command(args)?;
        }
        let requirements: Vec<_> = manifest
            .requirements
            .into_iter()
            .filter(|requirement| {
                requirement.platforms.is_empty() || requirement.platforms.contains(&platform_id)
            })
            .collect();
        let browser = platform
            .browser_url
            .or(common.browser_url)
            .map(|url| browser_address(&url).map(|address| (url, address)))
            .transpose()?;
        let run = match (manifest.kind, run) {
            (Kind::Application, Some(run)) => run,
            (Kind::Application, None) => return Err("Falta pipeline.run en gitstore.toml.".into()),
            (Kind::Documentation, None)
                if setup.is_empty()
                    && build.is_empty()
                    && outputs.is_empty()
                    && browser.is_none()
                    && requirements.is_empty() =>
            {
                Vec::new()
            }
            (Kind::Documentation, _) => {
                return Err(
                    "Una receta de documentación no admite preparación, compilación ni ejecución."
                        .into(),
                );
            }
        };
        Ok(Self {
            source,
            notes: manifest.notes,
            requirements,
            directory,
            setup,
            build,
            run,
            outputs,
            browser,
        })
    }

    pub fn commands(&self) -> String {
        if !self.is_runnable() {
            return "Repositorio de documentación. Abre el README para ver su contenido.".into();
        }
        let mut lines = vec![format!("Directorio: {}", self.directory)];
        for requirement in &self.requirements {
            lines.push(format!(
                "Comprobar {}  {}",
                requirement.name,
                requirement.command()
            ));
        }
        for (label, steps) in [
            ("Preparar", self.setup.as_slice()),
            ("Compilar", self.build.as_slice()),
            ("Ejecutar", std::slice::from_ref(&self.run)),
        ] {
            for args in steps {
                lines.push(format!("{label}  {}", command_line(args)));
            }
        }
        lines.join("\n")
    }

    pub fn requirements(&self) -> &[Requirement] {
        &self.requirements
    }

    pub fn is_runnable(&self) -> bool {
        !self.run.is_empty()
    }

    fn launch_stages(&self, prepare: bool) -> Vec<Stage> {
        let mut stages = vec![Stage::Run];
        if prepare && !self.setup.is_empty() {
            stages.push(Stage::Setup);
        }
        if prepare && !self.build.is_empty() {
            stages.push(Stage::Build);
        }
        stages
    }
}

fn validate_command(args: &[String]) -> Result<()> {
    let Some(program) = args.first() else {
        return Err("Cada comando requiere un programa.".into());
    };
    if !relative(program) || args.iter().any(|arg| arg.contains('\0')) {
        return Err("Hay un programa o argumento inválido en gitstore.toml.".into());
    }
    Ok(())
}

fn command_line(args: &[String]) -> String {
    args.iter()
        .map(|arg| format!("{arg:?}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn relative(value: &str) -> bool {
    !value.is_empty()
        && !value.contains([':', '\\', '\0'])
        && Path::new(value)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

fn inside(root: &Path, entry: &str) -> Result<PathBuf> {
    let joined = root.join(entry);
    let path = joined
        .canonicalize()
        .map_err(|err| format!("No se encontró {entry}: {err}"))?;
    if !path.starts_with(root) {
        return Err(format!("{entry} debe estar dentro del repositorio."));
    }
    Ok(path)
}

fn browser_address(url: &str) -> Result<SocketAddr> {
    let parsed = url::Url::parse(url).map_err(|_| "browser_url debe ser una URL HTTP local.")?;
    let host = match parsed.host() {
        Some(url::Host::Domain("localhost")) => IpAddr::V4(Ipv4Addr::LOCALHOST),
        Some(url::Host::Ipv4(ip)) if ip.is_loopback() => IpAddr::V4(ip),
        Some(url::Host::Ipv6(ip)) if ip.is_loopback() => IpAddr::V6(ip),
        _ => return Err("browser_url debe apuntar a localhost.".into()),
    };
    if parsed.scheme() != "http" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("browser_url debe usar HTTP local sin credenciales.".into());
    }
    Ok(SocketAddr::new(
        host,
        parsed.port_or_known_default().unwrap_or(80),
    ))
}

fn program(root: &Path, folder: &Path, args: &[String], cargo: &str) -> Result<Command> {
    let name = &args[0];
    let mut command = if name == "cargo" {
        backend::cargo(cargo, folder)
    } else if name.contains('/') {
        let mut path = folder.join(name);
        if cfg!(windows) && !path.exists() && path.extension().is_none() {
            path.set_extension("exe");
        }
        let path = path
            .canonicalize()
            .map_err(|err| format!("No se encontró {name}: {err}"))?;
        if !path.starts_with(root) || !path.is_file() {
            return Err(format!(
                "El ejecutable {name} debe estar dentro del repositorio."
            ));
        }
        backend::background(path)
    } else {
        let shim = match (cfg!(windows), name.as_str()) {
            (true, "npm") => Some("npm.cmd"),
            (true, "pnpm") => Some("pnpm.cmd"),
            _ => None,
        };
        let shim = shim.and_then(|shim| {
            std::env::var_os("PATH").and_then(|paths| {
                std::env::split_paths(&paths)
                    .map(|directory| directory.join(shim))
                    .find(|path| path.is_absolute() && path.is_file())
            })
        });
        backend::background(shim.as_deref().unwrap_or_else(|| Path::new(name)))
    };
    command
        .current_dir(folder)
        .args(&args[1..])
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN");
    Ok(command)
}

pub struct Running {
    child: Child,
    pub url: Option<String>,
    pub log: PathBuf,
}

impl Running {
    pub fn exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    pub fn stop(&mut self) -> Result<()> {
        if self.exited() {
            return Ok(());
        }
        let pid = self.child.id().to_string();
        let status = if cfg!(windows) {
            backend::background("taskkill.exe")
                .args(["/PID", &pid, "/T", "/F"])
                .output()
        } else {
            backend::background("kill")
                .args(["-TERM", "--", &format!("-{pid}")])
                .output()
        };
        if !status.is_ok_and(|result| result.status.success()) && !self.exited() {
            return Err("Gitstore no pudo detener el proceso.".into());
        }
        let until = Instant::now() + Duration::from_secs(4);
        while !self.exited() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(60));
        }
        if !self.exited() {
            return Err("El proyecto todavía no ha terminado.".into());
        }
        Ok(())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.url.is_some() {
            let _ = self.stop();
        }
    }
}

pub fn log_tail(path: &Path) -> String {
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let length = file.metadata().map_or(0, |data| data.len());
    let _ = file.seek(SeekFrom::Start(length.saturating_sub(12 * 1024)));
    let mut bytes = Vec::new();
    let _ = file.take(12 * 1024).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn open_log(name: &str) -> Result<(PathBuf, File)> {
    let directory = backend::state_path()
        .parent()
        .ok_or("Ruta de actividad inválida.")?
        .join("logs");
    fs::create_dir_all(&directory).map_err(|err| err.to_string())?;
    let path = directory.join(name);
    let log = File::create(&path).map_err(|err| err.to_string())?;
    Ok((path, log))
}

fn probe(mut command: Command, path: &Path, log: &File) -> Result<()> {
    command
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|err| err.to_string())?)
        .stderr(log.try_clone().map_err(|err| err.to_string())?);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut process = Running {
        child: command
            .spawn()
            .map_err(|err| format!("No se pudo iniciar el comando: {err}"))?,
        url: None,
        log: path.to_owned(),
    };
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = process.child.try_wait().map_err(|err| err.to_string())? {
            return if status.success() {
                Ok(())
            } else {
                Err(format!("El comando terminó con {status}."))
            };
        }
        if Instant::now() >= until {
            if process.stop().is_err() && process.child.kill().is_ok() {
                let _ = process.child.wait();
            }
            return Err("La comprobación superó el límite de 10 segundos.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn check_requirements<'a>(
    requirements: impl IntoIterator<Item = &'a Requirement>,
    root: &Path,
    directory: &Path,
    cargo: &str,
    path: &Path,
    log: &mut File,
) -> Result<()> {
    let mut failed = Vec::new();
    for requirement in requirements {
        let label = format!("{} · {}", requirement.name, requirement.command());
        writeln!(log, "== Comprobando {label} ==").map_err(|err| err.to_string())?;
        let outcome = program(root, directory, &requirement.check, cargo)
            .and_then(|command| probe(command, path, log));
        match outcome {
            Ok(()) => writeln!(log, "\nDisponible").map_err(|err| err.to_string())?,
            Err(err) => {
                writeln!(log, "\n{err}").map_err(|err| err.to_string())?;
                failed.push(format!("{label}\n{err}"));
            }
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Fallaron los requisitos del proyecto\n\n{}\n\n{}",
            failed.join("\n\n"),
            log_tail(path)
        ))
    }
}

pub fn review_requirements(id: u64, folder: &Path, recipe: &Recipe, cargo: &str) -> Result<String> {
    let root = folder.canonicalize().map_err(|err| err.to_string())?;
    let directory = inside(&root, &recipe.directory)?;
    let (path, mut log) = open_log(&format!("{id}-requirements.log"))?;
    check_requirements(
        &recipe.requirements,
        &root,
        &directory,
        cargo,
        &path,
        &mut log,
    )?;
    Ok(format!(
        "Requisitos comprobados · {} disponibles\n{}",
        recipe.requirements.len(),
        log_tail(&path)
    ))
}

pub fn launch(
    id: u64,
    folder: &Path,
    recipe: Recipe,
    cargo: &str,
    old_key: Option<&str>,
) -> Result<(Running, String)> {
    if !recipe.is_runnable() {
        return Err("Este repositorio es de documentación.".into());
    }
    let root = folder.canonicalize().map_err(|err| err.to_string())?;
    let directory = inside(&root, &recipe.directory)?;
    let mut hash = DefaultHasher::new();
    (backend::revision(&root)?, &recipe.source, &root).hash(&mut hash);
    let key = format!("{:016x}", hash.finish());
    let (path, mut log) = open_log(&format!("{id}.log"))?;
    let artifacts_present = recipe
        .outputs
        .iter()
        .all(|name| inside(&root, name).is_ok());
    let prepare =
        old_key != Some(key.as_str()) || !artifacts_present || backend::has_changes(&root)?;
    let stages = recipe.launch_stages(prepare);
    check_requirements(
        recipe.requirements.iter().filter(|requirement| {
            requirement
                .stages
                .iter()
                .any(|stage| stages.contains(stage))
        }),
        &root,
        &directory,
        cargo,
        &path,
        &mut log,
    )?;
    if prepare {
        for (label, steps) in [
            ("Preparación", &recipe.setup),
            ("Compilación", &recipe.build),
        ] {
            for args in steps {
                writeln!(log, "== {label} ==").map_err(|err| err.to_string())?;
                let status = program(&root, &directory, args, cargo)?
                    .stdout(log.try_clone().map_err(|err| err.to_string())?)
                    .stderr(log.try_clone().map_err(|err| err.to_string())?)
                    .status()
                    .map_err(|err| format!("No se pudo iniciar {}: {err}", args[0]))?;
                if !status.success() {
                    return Err(format!("{label} falló ({status}).\n{}", log_tail(&path)));
                }
            }
        }
    } else {
        writeln!(log, "Reutilizando los resultados de la última preparación.")
            .map_err(|err| err.to_string())?;
    }

    if let Some((_, address)) = &recipe.browser {
        if TcpStream::connect_timeout(address, Duration::from_millis(150)).is_ok() {
            return Err(format!("El puerto {} ya está en uso.", address.port()));
        }
    }
    writeln!(log, "== Ejecución ==").map_err(|err| err.to_string())?;
    let mut command = program(&root, &directory, &recipe.run, cargo)?;
    command
        .stdout(log.try_clone().map_err(|err| err.to_string())?)
        .stderr(log);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let child = command
        .spawn()
        .map_err(|err| format!("No se pudo ejecutar {}: {err}", recipe.run[0]))?;
    let mut running = Running {
        child,
        url: recipe.browser.as_ref().map(|(url, _)| url.clone()),
        log: path,
    };
    if let Some((_, address)) = recipe.browser {
        let until = Instant::now() + Duration::from_secs(45);
        loop {
            if running.exited() {
                return Err(format!(
                    "El servidor terminó antes de estar disponible.\n{}",
                    log_tail(&running.log)
                ));
            }
            if TcpStream::connect_timeout(&address, Duration::from_millis(150)).is_ok() {
                break;
            }
            if Instant::now() >= until {
                return Err(format!(
                    "El servidor no respondió en el puerto {}.\n{}",
                    address.port(),
                    log_tail(&running.log)
                ));
            }
            std::thread::sleep(Duration::from_millis(120));
        }
    }
    Ok((running, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_can_override_only_the_executable() {
        let config = "version=1\n[pipeline]\nbuild=[[\"go\",\"build\"]]\nrun=[\"./demo\"]\n[windows]\nrun=[\"./demo.exe\"]";
        let windows = Recipe::parse(config.into(), "windows").unwrap();
        let linux = Recipe::parse(config.into(), "linux").unwrap();
        assert_eq!(windows.build, linux.build);
        assert_eq!(windows.run[0], "./demo.exe");
        assert_eq!(linux.run[0], "./demo");
    }

    #[test]
    fn rejects_invalid_versions_paths_and_external_addresses() {
        assert!(Recipe::parse("version=2\n[pipeline]\nrun=[\"go\"]".into(), "linux").is_err());
        assert!(Recipe::parse("version=1\n[pipeline]\nrun=[\"../go\"]".into(), "linux").is_err());
        assert!(
            Recipe::parse(
                "version=1\n[pipeline]\nrun=[\"node\"]\nbrowser_url=\"http://example.com\"".into(),
                "linux"
            )
            .is_err()
        );
    }

    #[test]
    fn documentation_recipe_has_no_executable() {
        let config = "version = 1\nkind = 'documentation'\nnotes = 'Perfil de GitHub'";
        let recipe = Recipe::parse(config.into(), "windows").unwrap();
        assert!(!recipe.is_runnable());
        assert!(Recipe::parse(format!("{config}\n[pipeline]\nrun = ['git']"), "windows").is_err());
    }

    #[test]
    fn requirements_are_explicit_and_filtered_by_platform_and_launch_stages() {
        let config = r#"
version = 1

[[requirements]]
name = "Cargo"
check = ["cargo", "--version"]
stages = ["build"]

[[requirements]]
name = "Windows SDK"
check = ["./tools/check-sdk.exe"]
stages = ["build"]
platforms = ["windows"]

[pipeline]
build = [["cargo", "build"]]
run = ["./demo"]
"#;
        let linux = Recipe::parse(config.into(), "linux").unwrap();
        assert!(linux.commands().contains("Comprobar Cargo"));
        assert!(!linux.commands().contains("Windows SDK"));
        assert_eq!(linux.launch_stages(true), [Stage::Run, Stage::Build]);
        assert_eq!(linux.launch_stages(false), [Stage::Run]);
        let windows = Recipe::parse(config.into(), "windows").unwrap();
        assert_eq!(windows.requirements.len(), 2);
        assert!(Recipe::parse(config.replace("[\"build\"]", "[]"), "windows").is_err());
        assert!(
            Recipe::parse(config.replace("[\"cargo\", \"--version\"]", "[]"), "linux").is_err()
        );
    }

    #[test]
    fn requirement_checks_report_success_missing_program_and_nonzero_exit() {
        let root = std::env::current_dir().unwrap().canonicalize().unwrap();
        let path =
            std::env::temp_dir().join(format!("gitstore-check-test-{}.log", std::process::id()));
        let mut log = File::options()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let cargo = backend::Settings::default().cargo;
        let requirements = [
            ("Git", vec!["git", "--version"]),
            ("Herramienta ausente", vec!["./gitstore-test-missing"]),
            (
                "Git incompatible",
                vec!["git", "gitstore-test-invalid-command"],
            ),
        ]
        .map(|(name, check)| Requirement {
            name: name.into(),
            check: check.into_iter().map(String::from).collect(),
            stages: vec![Stage::Build],
            platforms: vec![],
        });
        let result = check_requirements(&requirements, &root, &root, &cargo, &path, &mut log);
        drop(log);
        fs::remove_file(&path).unwrap();
        let error = result.unwrap_err();
        assert!(
            error.contains("git version") && error.contains("Disponible"),
            "{error}"
        );
        assert!(error.contains("Herramienta ausente"), "{error}");
        assert!(
            error.contains("Git incompatible") && error.contains("El comando terminó"),
            "{error}"
        );
    }

    fn clone_and_launch(spec: &str) -> (PathBuf, Running) {
        let spec = std::env::var(spec).expect("set repository name and absolute destination");
        let (name, folder) = spec.split_once('|').unwrap();
        let (_account, repos) = backend::catalog().unwrap();
        let repo = repos.iter().find(|repo| repo.name == name).unwrap();
        let folder = PathBuf::from(folder);
        assert!(
            !folder.exists(),
            "test expects a fresh clone at {}",
            folder.display()
        );
        backend::clone_repo(repo, &folder).unwrap();
        let recipe = Recipe::load(&folder).unwrap();
        let cargo = backend::Settings::default().cargo;
        let (running, _) = launch(repo.id, &folder, recipe, &cargo, None).unwrap();
        (folder, running)
    }

    #[test]
    #[ignore = "opens the user's desktop application in a fresh clone"]
    fn clones_builds_and_opens_the_desktop_recipe() {
        let (folder, mut running) = clone_and_launch("GITSTORE_SMOKE_DESKTOP");
        std::thread::sleep(Duration::from_millis(600));
        assert!(
            !running.exited(),
            "desktop app returned: {}",
            log_tail(&running.log)
        );
        println!("Desktop recipe launched from {}", folder.display());
    }

    #[test]
    #[ignore = "installs and builds the user's web project in a fresh clone"]
    fn clones_builds_serves_and_stops_the_web_recipe() {
        let (folder, mut running) = clone_and_launch("GITSTORE_SMOKE_WEB");
        let address = browser_address(running.url.as_deref().unwrap()).unwrap();
        let mut connection = TcpStream::connect_timeout(&address, Duration::from_secs(5)).unwrap();
        connection
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let path = std::env::var("GITSTORE_SMOKE_HTTP_PATH").unwrap_or_else(|_| "/".into());
        write!(
            connection,
            "GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut response = String::new();
        connection.read_to_string(&mut response).unwrap();
        assert!(
            response.starts_with("HTTP/1.1 200"),
            "server response: {}",
            response.lines().next().unwrap_or_default()
        );
        assert!(response.contains("<html"));
        println!(
            "HTTP 200 received from the web recipe at {}",
            folder.display()
        );
        running.stop().unwrap();
        assert!(TcpStream::connect_timeout(&address, Duration::from_millis(250)).is_err());
    }
}
