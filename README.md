# Gitstore

<img src="assets/gitstore.png" alt="Icono de Gitstore" width="96">

Biblioteca de GitHub para clonar, actualizar y abrir proyectos locales. Los repositorios con un archivo `gitstore.toml` definen sus propios pasos de instalación, compilación y arranque.

## Instalación

Descarga el instalador de tu sistema desde [GitHub Releases](https://github.com/FelipeDanielH/gitstore/releases).

- **Windows 10 y 11, x64.** Ejecuta `Gitstore-0.1.0-windows-x64-setup.exe`. El instalador crea el acceso del menú Inicio para tu usuario. Para conectar GitHub, instala [Git para Windows](https://git-scm.com/download/win) y [GitHub CLI](https://cli.github.com/) si aún no los tienes.
- **Ubuntu 24.04, amd64.** Desde la carpeta de descarga, ejecuta `sudo apt install ./gitstore_0.1.0_amd64.deb`. APT instala las dependencias y Gitstore aparece en el menú de aplicaciones.

En **Configuración → Actualizaciones de Gitstore** puedes elegir **Estable** o **Beta**. Estable solo ofrece versiones finales. Beta también incluye versiones de prueba. **Buscar actualizaciones** consulta GitHub Releases sin usar tu sesión y ofrece el instalador compatible en el navegador. Cambiar de canal nunca instala una versión anterior.

Para distribuir una beta, usa una versión como `0.2.0-beta.1` en Cargo, genera los instaladores con el flujo **Installers** y publica sus archivos bajo el tag `v0.2.0-beta.1`, marcado como *pre-release* en GitHub. Conserva los nombres que genera el flujo para que Gitstore pueda localizar los instaladores.

## Inicio rápido

1. Abre Gitstore. Si GitHub CLI ya tiene una sesión, verás el catálogo. Si no, usa **Iniciar sesión** y autoriza en el navegador.
2. Selecciona un repositorio y pulsa **Clonar**. Puedes usar **Vincular carpeta** para registrar un clon existente sin descargarlo de nuevo.
3. Pulsa **Ejecutar**. La primera vez, Gitstore muestra los comandos que declaraste y pide autorización para esa receta. Una vez preparada la revisión, las siguientes aperturas reutilizan los resultados.
4. **Actualizar** usa fast-forward con una copia limpia en su rama principal. Gitstore prepara la nueva revisión al ejecutarla.
5. En un proyecto web, Gitstore abre la URL local cuando el servidor está disponible. Usa **Detener** para cerrarlo y **Ver actividad del proyecto** para consultar su salida mientras está corriendo.

El README aparece debajo de la barra de acciones. El botón **Ajustes**, a la derecha de esa barra, abre **Copia local**, **Requisitos** y **Compilación y ejecución**. Las copias sin receta todavía pueden configurarse manualmente para compilar con Cargo o lanzar un binario. El catálogo y los ajustes se guardan en `%LOCALAPPDATA%\Gitstore\library.json` en Windows, o en `$XDG_DATA_HOME/gitstore/library.json` en Linux (por defecto, `~/.local/share/gitstore/library.json`). Gitstore importa los ajustes anteriores de Rustore cuando todavía no tiene una biblioteca propia.

## gitstore.toml

Coloca el archivo en la raíz del repositorio. Ejemplo para un servidor Next.js con npm:

```toml
version = 1
platforms = ["windows", "linux"]

[[requirements]]
name = "Node.js"
check = ["node", "--version"]
stages = ["setup", "build", "run"]

[[requirements]]
name = "npm"
check = ["npm", "--version"]
stages = ["setup", "build", "run"]

[pipeline]
setup = [["npm", "ci", "--no-audit", "--no-fund"]]
build = [["npm", "run", "build"]]
run = ["npm", "run", "start", "--", "--hostname", "127.0.0.1", "--port", "4319"]
outputs = [".next/BUILD_ID"]
browser_url = "http://127.0.0.1:4319"
```

- `run` es un comando. `setup` y `build` son listas de comandos opcionales y se ejecutan en orden. Cada comando declara el programa y sus argumentos por separado.
- `directory` elige el directorio de trabajo, relativo a la raíz. Cada ruta de `outputs` también se resuelve desde la raíz y le indica a Gitstore qué debe volver a preparar si falta.
- `platforms` indica dónde funciona ese proyecto. Las tablas opcionales `[windows]` y `[linux]` pueden sustituir campos concretos de `[pipeline]`.
- `notes` muestra instrucciones del proyecto en **Ajustes → Requisitos**. Para un repositorio que solo contiene documentación, declara `kind = "documentation"` con `version = 1`.
- `browser_url` es opcional y admite HTTP local. Usa un puerto diferente para cada proyecto web que quieras mantener abierto al mismo tiempo.

La misma receta puede invocar herramientas de otros lenguajes si están instaladas en el sistema. Configura las credenciales y dependencias externas en tu entorno local.

### Comprobar herramientas del proyecto

- Cada `[[requirements]]` declara el nombre que verá el usuario, el programa y los argumentos de `check`, y una o más etapas en `stages`. El comando se ejecuta desde `pipeline.directory` y debe terminar con código `0`. Usa `platforms = ["windows"]` o `platforms = ["linux"]` para requisitos específicos de un sistema.
- **Ejecutar** comprueba los requisitos de las etapas que va a realizar. Si reutiliza una compilación, comprueba solamente los requisitos de `run`. Una verificación fallida detiene el flujo y su detalle aparece en **Actividad**.
- En **Ajustes → Requisitos**, **Comprobar requisitos** revisa todas las herramientas declaradas para tu sistema y muestra el resultado en el mismo panel. El botón aparece desactivado si todavía no hay comprobaciones disponibles. La revisión de una receta nueva o modificada incluye los comandos de verificación en su autorización.
- `node --version` comprueba que Node esté disponible y muestra su versión. Para exigir una versión concreta, declara un comando de comprobación que termine con un código distinto de `0` si la versión no cumple.
- `requirements` es opcional y sirve para comprobar herramientas. `pipeline.setup` sigue definiendo la preparación del proyecto, como descargar las dependencias de un archivo de bloqueo.

## Requisitos

- Git y GitHub CLI disponibles en PATH.
- Las herramientas que declare cada receta. Usa **Configuración** para indicar la ruta de Cargo si no está en PATH.
- Las dependencias que requiera cada aplicación que compiles o abras.

Para compilar Gitstore, ejecuta `cargo build --release`. El ejecutable queda en `target/release/gitstore.exe` en Windows y `target/release/gitstore` en Linux.
