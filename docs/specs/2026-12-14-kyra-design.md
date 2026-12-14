# Kyra — diseño v1

**Estado:** diseño para aprobación · **Fecha:** 2026-12-14 · **Nombre:** Kyra (por la husky del autor)

## 1. Intención

El flujo de trabajo del autor ya es agéntico: trabaja en la terminal y los agentes (Claude Code, Codex) escriben casi todo,
guiados por gentle-ai (ODD, RDD, `odd/tasks`, Engram, CodeGraph). Hoy el único lugar donde ve código es GitHub (PRs,
reviews, deploys), y lo ve tarde, cuando el trabajo ya terminó.

Kyra es su **espacio de trabajo en vivo** en macOS: una terminal propia y, alrededor, paneles donde ve **mientras sucede**
lo que los agentes producen, las decisiones que se toman y a qué código afectan. El objetivo es que el contexto mental del
humano siga el ritmo del trabajo de los agentes.

### Principio rector

**Transparencia para que el humano decida** ("Iron Man decide, Jarvis ejecuta"; siempre un humano en el ciclo). Todo lo que
el agente **produce** y necesita revisión es visible en Kyra: bloques de código, diffs, decisiones, evidencias de pruebas.
Lo que **no** se muestra es el ruido: procesos en segundo plano y la salida cruda de comandos. Kyra filtra para el humano
y no vuelca todo lo que pasa.

## 2. Metas, no-metas y anti-metas

**Metas v1**
1. Terminal integrada y normal: `claude`, `codex`, `zellij` o cualquier comando corren igual que en la Terminal de macOS.
2. Vista en vivo de los diffs por archivo y de los bloques de código que generan los agentes.
3. Vista de los artefactos `.md` del flujo (`odd/tasks/*.md`, specs, planes, WIKI) mientras se escriben.
4. Decisiones conectadas a su impacto: Engram, el `## Log` de `odd/tasks` y CodeGraph (quién depende de qué cambió).
5. Varios agentes en paralelo: ver qué hace cada uno y detectar cuando chocan (ver §6.3).
6. GitHub dentro de Kyra: PRs, diff, comentarios, checks y estado de deploy; además, seguir lo que el agente está leyendo
   cuando revisa un PR.
7. Logs de contenedores (Docker/OrbStack) ordenados por proyecto de compose y por contenedor.
8. Panel de evidencias de e2e y smoke tests: respuestas de API más capturas del front (video como secundario).
9. Credenciales que el humano ve y el agente no puede leer (sandbox, §7).
10. Ligera: un presupuesto de RAM medido contra VS Code (§8).

**No-metas v1**
- No es un editor de código. No hay LSP, Tree-sitter, autocompletado ni edición como función central.
- Sin botones de aceptar/rechazar. El humano responde a los agentes **escribiendo texto en la terminal**, como hoy.
- Sin APU ni Roshi en v1 (§10).
- Solo macOS.

**Anti-metas** (fracaso aunque funcione)
- **Kyra se mete en la terminal.** Warp convirtió la terminal en el agente y eso rompió el flujo del autor. La terminal de
  Kyra nunca intercepta, reescribe ni "asiste" lo que se teclea.
- **Kyra ahoga al humano en ruido.** Si para revisar hay que leer todo lo que pasó, Kyra falló.
- **Kyra pesa como VS Code.**
- **Kyra depende de un proveedor de modelos.** Observa lo que los agentes producen; no se integra con la API de ninguno.

## 3. Restricciones

- macOS (Apple Silicon), app de escritorio.
- Stack decidido: **Tauri 2 + Svelte 5 + TypeScript + xterm.js**, con el backend en **Rust**.
- Los secretos nunca entran en logs, en la salida que ve el agente ni en la telemetría.
- Engram y CodeGraph siguen siendo sistemas independientes: Kyra los **lee** y no los reemplaza ni los modifica.
- La prosa del producto y de los docs puede ir en español (mexicano); el código, los identificadores y los comentarios van
  en inglés.

## 4. Enfoques considerados

| Enfoque | A favor | En contra | Veredicto |
|---|---|---|---|
| **Tauri 2 + Svelte 5 + xterm.js, backend Rust** | Lo que más se ve (Markdown, Mermaid, diffs, imágenes) se renderiza en web con librerías maduras; Rust para PTY, watchers, SQLite y `gh`; streaming Rust→UI con `tauri::ipc::Channel` (verificado en tauri.app). | No es 100% nativo; la RAM se mide, no se supone. | **Elegido** |
| SwiftUI nativo + SwiftTerm | La mejor sensación de Mac y el mejor rendimiento. | Markdown, Mermaid y diffs terminan en un WKWebView de todos modos; atado a macOS; Swift no está en el stack del autor. | Descartado |
| Partir de Zed | Ya trae terminal, git y panel de agentes. | Sus extensiones solo agregan lenguajes, temas, depuradores, snippets y servidores MCP; **no paneles propios** (verificado en zed.dev/docs/extensions). Habría que mantener un fork enorme. | Descartado |
| Electron / TUI | — | Electron pesa demasiado; una TUI no puede mostrar bien Mermaid, imágenes ni Markdown. | Descartados de entrada |

## 5. Arquitectura

```
┌──────────────────────────── Kyra.app (Tauri) ────────────────────────────┐
│ UI (Svelte 5, WKWebView)                                                 │
│  Terminal(xterm.js) · Agentes · Diffs/Código · Artefactos .md ·          │
│  Decisiones · GitHub · Logs de contenedores · Evidencias · Credenciales  │
│            ▲ tauri::ipc::Channel (streams)      │ commands               │
│ Backend (Rust)                                   ▼                        │
│  pty · sessions · fs_watch · git · agent_events · engram · codegraph ·   │
│  github(gh) · containers(docker API) · evidence · secrets_broker ·       │
│  sandbox(Seatbelt)                                                       │
└──────────────────────────────────────────────────────────────────────────┘
     │ PTY dentro de sandbox            │ lecturas                 │ fuera del sandbox
  agentes (claude, codex…)     disco · git · Engram · CodeGraph · gh · docker   broker de credenciales
```

Fuentes de datos (todo de solo lectura, salvo el PTY y el broker):

| Fuente | Qué aporta | Cómo |
|---|---|---|
| Disco + git del repo/worktree de cada sesión | diffs en vivo, artefactos `.md`, evidencias | file watcher acotado a los repos abiertos, `git diff` |
| Eventos de herramientas del agente | qué archivo lee, qué PR abre, qué bloque de código escribe | hooks de Claude Code y Codex (el mismo mecanismo que APU instala en `worker/local/install.py`), más el historial de sesión que Claude Code guarda en disco. **Codex: verificar** qué expone antes de prometerlo. |
| Engram | decisiones y memoria | API HTTP local (hoy en `127.0.0.1:7437`) |
| CodeGraph | dependientes del símbolo cambiado ("dónde afecta") | índice `.codegraph/` (SQLite) o su CLI de solo lectura |
| GitHub | PRs, diff, comentarios, checks, deploys | `gh` con la sesión del usuario |
| Docker / OrbStack | logs de contenedores | API de Docker (OrbStack es compatible) |

## 6. Comportamiento

### 6.1 Terminal e interacción con los agentes
- PTY real en Rust y render con xterm.js; varias pestañas y splits (Kyra reemplaza el rol de layout de Zellij/tmux).
- El humano escribe a los agentes **en la terminal**. Kyra puede ofrecer un campo de redacción que **teclea** el texto en el
  PTY de la sesión elegida, sin reinterpretarlo.
- Kyra nunca intercepta la entrada ni modifica la salida de la terminal.

### 6.1.1 Sesiones que sobreviven a Kyra *(decisión del autor)*
- **Los agentes siguen vivos si Kyra se cierra o se cae, y Kyra se reconecta al volver a abrir.** Por eso los PTY viven en
  un **proceso aparte** (un daemon de sesiones, estilo tmux) y la app es un cliente que se conecta a él. Esta separación
  se construye desde el paso 1.
- **Si no se puede reconectar** (por ejemplo, después de reiniciar la Mac), se tiene que poder retomar donde se quedó
  cada agente. Como un proceso muerto ya no puede guardar nada, Kyra guarda **mientras corre**, no al morir *(decisión del
  diseñador)*:
  - por carril, de forma continua: agente, repo/worktree, rama, cwd, el id de sesión del agente, el último estado y el
    scrollback reciente;
  - al retomar, Kyra relanza el agente con su propio mecanismo de reanudación (p. ej. `claude --resume <id>`; el de Codex
    está **por verificar**) y teclea en el PTY un mensaje de retoma con el resumen del carril;
  - "lo aprendido" ya vive en Engram y en el `## Log` de `odd/tasks`, porque el flujo de gentle-ai lo guarda durante el
    trabajo. Kyra no lo duplica: lo enlaza en el resumen de retoma.

### 6.2 Qué se muestra y qué no
- **Se muestra:** diffs por archivo, bloques de código del agente, artefactos `.md`, decisiones, PR y comentarios bajo
  revisión, archivos que el agente abre para analizar, evidencias.
- **No se muestra:** procesos en segundo plano, salida cruda de comandos y polling. Ese ruido ya queda en la terminal si
  hace falta.

### 6.3 Varios agentes en paralelo
- Cada sesión de terminal es un **carril**: agente (claude/codex), repo/worktree, rama y estado (trabajando / esperando
  tu respuesta / inactivo).
- Una vista general muestra todos los carriles con el último archivo tocado y el último bloque de código de cada uno.
- **Sinergia:** Kyra avisa cuando dos carriles tocan el mismo archivo o, con CodeGraph, símbolos que dependen entre sí.
  Así puedes coordinarlos antes de que choquen.
- Kyra avisa cuando un carril está **esperando tu respuesta**, para que ningún agente se quede parado sin que lo sepas.

### 6.4 Decisiones e impacto
- Una decisión (entrada de Engram o línea `L#` del `## Log`) se enlaza con los archivos y símbolos que cambiaron después.
- Para un símbolo cambiado, CodeGraph da sus dependientes y Kyra los muestra como "afecta a N lugares".

### 6.5 GitHub
- Lista de PRs del repo, diff, comentarios en línea, checks y estado de deploy.
- Si le pides al agente "revisemos el PR X", Kyra abre ese PR y resalta lo que el agente va leyendo (vía eventos de
  herramientas).
- Las respuestas a comentarios las escribe el humano o el agente, siempre por la terminal: Kyra no publica por su cuenta.

### 6.6 Logs de contenedores
- Agrupados por proyecto de compose y por contenedor; filtro por texto y nivel; carga incremental.
- Alineados en el tiempo con la terminal: cuando un test falla, se ve el log del contenedor de ese momento.
- La salida pasa por la misma redacción de secretos del §7.

### 6.7 Evidencias de e2e y smoke
- Kyra **encuentra** la evidencia, no la genera: vigila las carpetas de resultados que ya usan los tests (p. ej. Playwright).
- Una corrida = respuestas de API (status, body y headers redactados) + capturas del front (+ video, opcional), agrupadas
  por ambiente (local / QA / prod), según `local-tests/sol-XXXX/<ambiente>/`.
- Galería con miniaturas que se cargan al abrirlas; el video se reproduce solo al pedirlo.
- Exportar una corrida como paquete para adjuntarla al PR o a la SOL. **Propuesta del diseñador**, no pedida.

## 7. Seguridad: credenciales y sandbox

**Problema verificado.** Las reglas `deny` de Claude Code "no son un bloqueo completo": no aplican a un script que abre el
archivo por su cuenta ni a un `grep -r` (code.claude.com/docs/en/permissions). En la configuración actual del autor,
`deny` cubre `.env*`, `~/.credentials/**`, `**/secrets/*`, `*.pem` y `*.key`, pero **no `*.txt`**, y el sandbox está
apagado. Codex no se revisó.

**Modelo:**
1. **Sandbox por sesión.** Cada terminal de agente arranca dentro de un sandbox de macOS (Seatbelt / `sandbox-exec`, el
   mismo primitivo que usa `anthropics/sandbox-runtime`) que bloquea la lectura de las rutas de credenciales para la sesión
   **y sus procesos hijos**, y limita la escritura al repo/worktree. Funciona igual con cualquier agente.
2. **Las credenciales siguen siendo archivos** (p. ej. los `.txt` actuales), ubicados fuera del alcance del sandbox. No se
   guarda un secreto por entrada en el Keychain (el autor lo descartó por ser inmanejable por repo).
3. **Broker de ejecución.** Los scripts que necesitan credenciales los ejecuta Kyra **fuera** del sandbox:
   - No hay registro manual de scripts. El agente corre **cualquier** comando a través de Kyra y cita las credenciales
     **por nombre** en lugar de por ruta, p. ej. `--token-file {{icarus.qa.token}}`. Kyra reemplaza la referencia por un
     archivo temporal `0600` (o por el valor, según la credencial) que existe solo durante esa ejecución.
   - **El ambiente lo da la credencial**, no una bandera: medido, los harnesses reales no usan `--qa/--prod`
     (`gps_sim.py` decide por `--es` o `--track-url`; `qa_acceptance.py` por `--base` y `--token-file`). Cada credencial
     se registra con su ambiente. Si el comando cita una de prod, va en rojo y pide aprobación (punto 4).
   - Las credenciales son **del repo/proyecto**, no del worktree: un worktree nuevo o un e2e recién generado usa las
     mismas.
   - La salida (incluidos los headers) se redacta antes de llegar al agente: token, passphrase, etc. Se puede portar la
     lógica de `worker/redact.py` de APU.
4. **Humano en el ciclo para lo riesgoso.** La primera vez que un script **nuevo o modificado** usa credenciales de QA o
   de prod, Kyra muestra el script o su diff y espera tu aprobación. Después corre libre hasta que el archivo cambie.
   Con credenciales de local nunca pregunta.
   - **La aprobación se da en una línea de aprobación propia de Kyra**, fuera de la terminal del agente, que aparece solo
     cuando hay algo pendiente. El agente no puede escribir en ella. *(Decisión del autor.)*
   - Es texto libre, en el lenguaje del autor: "vale Kyra, vamos con eso", "Kyra, ejecútalo así", "está bien, pero que no
     se le replique la decisión al agente". *(Decisión del autor.)*
   - **Ante la duda, no se aprueba:** un texto que Kyra no puede clasificar con certeza como aprobación se trata como no
     aprobado, y Kyra pregunta de nuevo en esa misma línea. Antecedente medido en APU: un parser de gates leyó un rechazo
     como aprobación. Se parte de la lógica determinista de `worker/gates` de APU y no de un modelo, para no depender de un
     proveedor (anti-meta). *(Decisión del diseñador.)*
   - El agente recibe solo el **resultado** de la ejecución (redactado), nunca el texto de la aprobación.
     *(Decisión del diseñador, a partir del ejemplo del autor.)*
   - Motivo: sin esto, el agente podría escribir un script que imprima el token codificado (base64, al revés, en pedazos)
     y la redacción no lo taparía.
5. El ambiente activo siempre está visible; prod se muestra en rojo.
6. El humano ve y edita las credenciales desde Kyra.

**Por verificar antes de implementar:** si un proceso del mismo usuario puede leer las variables de entorno de otro en
macOS (afectaría la inyección del broker); qué expone el sandbox de Codex.

## 8. Rendimiento

- **Presupuesto de RAM medido:** Kyra contra VS Code, abriendo el mismo workspace con una sesión de agente activa. El número
  se fija con la primera medición; a partir de ahí, una regresión contra ese número es un bug.
- Paneles que se cargan solo al abrirlos; listas, logs y diffs largos por partes; watchers solo de los repos abiertos; sin
  procesos de extensión.

## 9. Alcance de v1 (orden sugerido)

1. Shell de la app: ventanas, splits, terminal PTY + xterm.js, carriles por sesión.
2. Watchers de disco y git: diffs en vivo y artefactos `.md` renderizados (Markdown + Mermaid).
3. Eventos de agente (hooks de Claude Code primero): bloques de código, archivos leídos, estado "esperando respuesta".
4. Varios agentes: vista general y aviso de choques.
5. Decisiones: Engram + `## Log` + CodeGraph.
6. GitHub vía `gh`.
7. Sandbox + broker de credenciales + redacción.
8. Logs de contenedores.
9. Evidencias.
10. Medición de RAM desde el paso 1, en cada entrega.

## 10. Después de v1

- **APU** entra como una fuente más (sus runs, fases, gates y artefactos) cuando su MCP local esté terminado. Ese es un
  proyecto aparte, en `agents_worker`. Igual que en v1, la interacción con APU es por texto, sin botones.
- **Limpieza de evidencias** *(decisión del autor)*: la evidencia local es temporal. Su destino es el impl-summary, que
  vive en la página DEV-SOL de la tarea en Notion. Cuando la evidencia de una corrida ya está documentada ahí, Kyra la
  marca como "documentada" y ofrece borrar sus imágenes y videos (los scripts de la SOL se quedan). Borrar pide
  confirmación en la línea de aprobación de Kyra. **Cómo comprobar** que está en la DEV-SOL se define cuando termine
  la skill del impl-summary. Hasta entonces Kyra no ofrece borrar nada.
- **Roshi** queda fuera: se independiza de APU y no está en el flujo del autor.
- Codex y otros agentes al nivel de Claude en los eventos de herramientas, según lo que expongan.

## 11. Decisiones del diseñador (tras la revisión del builder)

Marcadas como decisiones del diseñador; el autor puede corregirlas.

- **Interfaz del broker:** el agente invoca un comando `kyra run -- <comando con referencias {{credencial}}>` que habla con Kyra
  por un socket Unix local. Kyra ejecuta el script fuera del sandbox con las credenciales como variables de entorno **solo
  de ese proceso** y devuelve la salida redactada. Si la verificación del §7 muestra que otro proceso del mismo usuario
  puede leer ese entorno, se cambia a un archivo temporal legible solo durante la ejecución.
- **Qué se sandboxea:** **todas** las pestañas de terminal, porque un agente puede arrancar en cualquiera. El humano ve las
  credenciales en el panel de Kyra, no desde la shell. Kyra deriva una lista de permisos (repo/worktree y su `.git` padre,
  `~/.claude`, `~/.codex`, cachés, Engram local, red) y la ajusta midiendo. `sandbox-exec` está marcado como obsoleto por
  Apple, pero es lo que usan Claude Code y Codex; se acepta para v1.
- **Hooks:** Kyra agrega **su propia** entrada de hook en la configuración global de Claude Code y de Codex, sin tocar las
  de gentle-ai ni las de APU, de forma idempotente (el patrón de `install_hooks` de APU). Cada PTY lleva `KYRA_SESSION_ID`
  en su entorno para atar cada evento a su carril. Si no hay hook, se usa el historial de sesión en disco.
- **Decisión → código (§6.4):** en v1 es una heurística: lo que cambió en el mismo carril/rama desde esa decisión hasta la
  siguiente. Cuando la entrada de `## Log` o de Engram nombra archivos o símbolos, esa referencia explícita manda.
- **Codex en v1:** puede tener carriles reducidos (diffs de disco/git, sin estado "esperando respuesta" ni bloques de
  código) si sus hooks no exponen más.
- **Señales:** "esperando tu respuesta" sale de los hooks del agente (notificación o fin de turno). "Un test falló" sale de
  los archivos de resultados de los tests. Kyra **no** lee la salida de la terminal para inferir nada.
- **Proceso de sesiones:** medido con tmux como referencia: ~4 MB con 5 terminales sin actividad y ~19 MB con 10 terminales
  y ~10k líneas de historial en 5 de ellas; una sesión de Claude Code ronda 221 MB. El daemon de Kyra (Rust) se mide en
  el paso 1, y el historial por terminal lleva un tope de líneas.
- **Fuentes de credenciales (varían según el repo, dicho por el autor).** Así se han manejado en las features recientes
  (medido en Engram y en disco el 2026-12-14):
  - tokens sueltos en archivos `0600` sin formato (`qa_token`, `prod-token.txt`, `track_key`), escritos con
    `pbpaste > archivo` desde otra terminal y guardados en el **scratchpad de la sesión del agente**
    (`/private/tmp/claude-501/...`). Eso tiene dos problemas: el agente puede leerlos (es su propia carpeta) y se pierden
    al reiniciar. Ya pasó: un token de prod quedó en una sesión vieja y una ApiKey de QA nunca se guardó;
  - `.env` copiado del checkout principal a cada worktree (icarus), protegido solo por un hook;
  - tokens generados al momento por un comando (`gcloud auth print-access-token`);
  - scripts de e2e en `local-overrides/sol-XXXX-e2e/` que reciben la credencial como **ruta a un archivo**
    (`--track-key-file`), no como variable de entorno;
  - claves en texto plano dentro de configuración versionada (`serverless-qa.yml`). Es un hallazgo aparte, no algo que
    Kyra deba replicar.

  Por eso Kyra declara **por repo y ambiente** una lista de fuentes, cada una de un tipo: archivo con token suelto,
  archivo `CLAVE=valor`, o comando que lo genera. Y declara cómo se entrega al script: variable de entorno o **ruta a un
  archivo temporal** `0600` que existe solo mientras corre el script. Kyra da a esos archivos un **hogar durable** fuera
  del scratchpad y fuera del sandbox, y el humano los carga desde Kyra (que reemplaza el `pbpaste > archivo`).
- **Carpeta `local-tests` *(decisión del autor)*.** Las pruebas se ordenan fuera de los repos (una SOL puede tocar
  varios), **primero por SOL y luego por ambiente**, porque las pruebas son las mismas y solo cambia el ambiente:
  ```
  local-tests/
    sol-XXXX/
      <scripts y specs>        one copy, shared by every environment
      local/  qa/  prod/       evidence + non-secret config (base URLs) per environment
  ```
  - El panel de evidencias lee `local-tests/sol-XXXX/<ambiente>/`. Además registra los archivos nuevos que aparecen en la
    carpeta del comando mientras corre, para pruebas que todavía no sigan la convención.
  - `local-tests` **no** guarda credenciales: el agente escribe ahí.
  - `local-overrides` sigue existiendo para lo que no son pruebas (overrides de compose, proxies). Las carpetas
    `sol-*-e2e` actuales se migran a `local-tests`; la migración es una tarea aparte de Kyra.
- **Estado de deploy en v1:** GitHub (Deployments/Actions vía `gh`). Dokploy u otros sistemas quedan para después.

## 12. Lo que queda a criterio de quien construya

- Las librerías concretas de Markdown, Mermaid, diff e imágenes en la UI.
- El formato interno de eventos entre Rust y la UI.
- El layout exacto de los paneles y los atajos de teclado.
- Cómo descubrir las carpetas de evidencias de cada repo (convención o configuración por repo).
- La ubicación por defecto de los archivos de credenciales, siempre que quede fuera del sandbox.
