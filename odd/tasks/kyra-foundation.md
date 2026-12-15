# kyra-foundation

Objetivo: base de Kyra: daemon de sesiones, app Tauri, terminal xterm.js, carriles y línea base de RAM (diseño §9 paso 1).
Rama: `FEATURE-Kyra_foundation` (repo nuevo; `main` solo lleva el commit inicial de docs) · Entrega: **solo local** (ramas y merges locales, sin remoto, sin push ni PR) · Runner: `cargo test` + `pnpm vitest run`.
Diseño: `docs/specs/2026-12-14-kyra-design.md` · Detalle técnico por tarea: `docs/superpowers/plans/2026-12-14-kyra-plan-1-foundation.md`.

## Specs

- **S1 — Terminal dentro de Kyra.** "pues estaría mejor si estuviera en un sólo lugar todo, es decir, que esté dentro de kyra la terminal"
  Aceptación: PTY real con xterm.js; `vim`, `htop` y `claude` se comportan como en Terminal.app.
- **S2 — Kyra no se mete en la terminal.** "su flujo agéntico y el hecho de tener que hacer todo con agentes me afectaba a mi flujo que ya tengo, no es que esté mal pero no va con mi visión de flujo de trabajo."
  Aceptación: los bytes tecleados llegan al PTY sin cambios y la salida del PTY llega a xterm.js sin cambios (plan T1, T2, T6).
- **S3 — Las sesiones sobreviven a Kyra.** "que sigan vivos y Kyra se reconecte al abrir, en dado caso que no se pueda reconectar, deberían de guardar lo aprendido y donde se quedaron para poder retomarlo"
  Aceptación: cerrar Kyra no mata ninguna sesión; al reabrir aparecen todos los carriles con su salida reciente; el estado de cada carril se guarda en disco mientras corre (plan T3, T4, T5, T7). La reanudación del agente (`--resume`) va en el plan de eventos de agente.
- **S4 — Ligera.** "me gustaría que sea lo más ligero posible, que no me consuma tanta ram como lo hace vscode"
  Aceptación: tope de historial por terminal (10,000 líneas + 8 MiB); tabla de RAM medida contra VS Code en el mismo workspace (plan T2, T8).
- **S5 — Varios agentes como carriles.** "si tengo más de un agente ejecutando en paralelo, me gustaría poder ver en Kyra que es lo que está haciendo cada agente y poder mantener una sinergia en ello"
  Alcance en este feature: cada sesión es un carril visible con comando, carpeta y estado; cada PTY lleva `KYRA_SESSION_ID` (plan T2, T6). Los avisos de choque entre carriles van en otro plan.
- **S6 — Stack.** "Vamos con Tauri 2, Svelte 5 y xterm.js"
- **S8 — Buenas prácticas.** "no te olvides de buenas prácticas, principios de desarrollo de software, arquitectura limpia, etc."
  Aceptación (cada tarea y cada revisión): las dependencias apuntan hacia adentro (`kyra-protocol` no depende de nada de Kyra; la lógica de sesiones no conoce el socket ni Tauri; la UI no conoce el formato del socket); una responsabilidad por archivo/módulo; SOLID y DRY sin abstracciones prematuras (YAGNI); errores tipados y propagados, nunca tragados ni `unwrap()` en código de producción; nombres que dicen qué hacen.
- **S9 — Estructura de carpetas que no haya que rehacer.** "la estructura de carpetas, en Apu tuvimos que reorganizar todo"
  Aceptación: el árbol del plan (sección File Structure) se respeta; `sessions/` no importa `ipc/` ni `persistence/`; `main.rs` sin lógica; ningún componente Svelte importa `@tauri-apps/api` fuera de `platform/tauri.ts`; ningún archivo concentra responsabilidades de otro módulo.
- **S7 — Se le habla al agente escribiendo.** "que se escriba el texto que tengo que enviar como se hace actualmente con los agentes"
  Alcance en este feature: la entrada va solo por la terminal; sin botones.

Fuera de este feature: sandbox y credenciales (las sesiones de este feature **no** están en sandbox), diffs, eventos de agente, decisiones, GitHub, logs de contenedores, evidencias.

## Tasks

| ID | Specs | Plan | Ruta | Estado | Commit |
|---|---|---|---|---|---|
| T1 | S2, S8 | Task 1: workspace + `kyra-protocol` | delegada (subagente sonnet + revisor) | hecha, revisión aprobada | 19914df, edcc7e2, d523679 |
| T2 | S2, S4, S5, S8, S9 | Task 2: `Scrollback` + `Session` + `pty/` | delegada (subagente + revisor) | hecha, revisión aprobada (1 ronda) | 16d3bfa, a060cb9 |
| T3 | S3, S4, S8, S9 | Task 3: registry + socket server | delegada (subagente + revisor) | hecha, revisión aprobada (1 ronda) | 659e9d5, 24da424, db2e470, e5f17f4 |
| T4 | S3, S8, S9 | Task 4: snapshot `sessions.json` | delegada (subagente + revisor) | hecha, revisión aprobada (1 ronda) | cf8e70d, 94dfc91 |
| T5 | S3, S6, S8, S9 | Task 5: Tauri + `DaemonClient` | delegada (subagente + revisor) | hecha, revisión aprobada (1 ronda) | 6d70286, 788d817, 4fcfac1 |
| T6 | S1, S2, S5, S7, S8, S9 | Task 6: terminal, carriles, pestañas, split | delegada (subagente + revisor) | hecha, revisión aprobada (1 ronda); prueba a mano pendiente (con T7) | 1b3aa21, 9f5cf57 |
| T7 | S3, S4, S8, S9 | Task 7: salir sin matar + restaurar | delegada (subagente + revisor) | hecha, revisión aprobada (1 ronda); prueba a mano pendiente (con T6) | dfa6205, 3b66535 |
| T8 | S4 | Task 8: línea base de RAM | delegada (script) + con el autor (mediciones) | script hecho, revisión aprobada (1 ronda); mediciones pendientes | 40040aa, a2dcd1d |

Pronóstico: ~1,500–2,000 líneas escritas (Rust + TS, sin contar el scaffold generado). Los commits siguen siendo por unidad de trabajo, reviewables; la integración es un merge local a `main`.

## Log

- **L1 (2026-12-14, pedido original, verbatim):** "Con base en el conocimiento de mi stack que usa con agentes de IA, más el conocimiento de APU, me gustaría que analicemos una forma de poder crear un nuevo proyecto con el cual pueda visualizar la información de lo que estoy creando tanto en código con en los .md que se generan. Un IDE personalizado ya que últimamente no uso vscode y quiero adaptar lo nuevo aquí. Analicemos este contexto que generé con ChatGPT en mi celular:" (seguido del documento "Contexto del proyecto: Developer Environment & Agentic Ecosystem").
- **L2 (2026-12-14):** brainstorming completo; diseño aprobado por el autor ("Lo apruebo, pasemos al plan de implementación"). El diseño se divide en un plan por subsistema; este feature es el plan 1.
- **L3 (2026-12-14, corrección del autor, verbatim):** "No te olvides de que también usamos odd, podríamos haber creado el plan con odd porque con odd mantenemos todo registrado tanto en el .md como en engram". Se crea este documento y su copia en Engram. El plan técnico se conserva como detalle por tarea, referenciado desde la tabla.
- **L4 (2026-12-14, autor, verbatim):** "Por cierto, este repo es sólo local, así que todo lo que hagamos será en local, las ramas, merges, etc." La entrega cambia a merges locales; no hay push, PR ni cadena de PRs.
- **L5 (2026-12-14, autor, verbatim):** "Por cierto, no te olvides de buenas prácticas, principios de desarrollo de software, arquitectura limpia, etc." Se agrega S8; aplica a todas las tareas desde T2 y se revisa también en T1.
- **L6 (2026-12-14):** el autor elige ejecución con subagentes. Repo local creado (`main` 016ddaa) y rama `FEATURE-Kyra_foundation`. T1 hecha: la ronda de corrección encontró que la prueba de frame truncado no podía fallar (`is_err()` aceptaba un error JSON); ahora exige `Io(UnexpectedEof)`.
- **L7 (2026-12-14, autor, verbatim):** "Claro, también un buen arbol de trabajo, no nos vaya a pasar como en Apu que tuvimos que rehacer todo".
- **L8 (2026-12-14, autor, verbatim):** "la estructura de carpetas, en Apu tuvimos que reorganizar todo". Se propone estructura por capacidad (`sessions/` núcleo; `pty/`, `ipc/`, `persistence/` adaptadores; `main.rs` solo arma; en la app `daemon/`, `commands/`, `lifecycle.rs`, `features/*` y `platform/tauri.ts` como único punto de contacto con Tauri). El registro avisa cambios y `main.rs` los conecta al guardado. Aprobada: "Sí, la apruebo, arranca la tarea 2". Se agrega S9 y se ajustan las rutas del plan (T2–T7).
- **L9 (2026-12-14):** T2 hecha. La revisión encontró que terminar una sesión mandaba solo SIGHUP (un proceso que lo ignora sobrevivía) y podía señalar un pid reutilizado; corregido con escalada a SIGKILL y error tipado si ya terminó. Autor: "Va, sigue con la tarea 3".
- **L10 (2026-12-14):** T3 en ronda de corrección: un Replay de más de ~3 MiB no cabía en un frame (se cae la reconexión de sesiones pesadas); se decide historial en pedazos de 1 MiB + `ReplayEnd`. También: fuga de hilo/fd por cliente desconectado y canal sin tope. El autor pide seguir T3→T8 de corrido.
- **L11 (2026-12-14, autor, verbatim):** "Pero podemos evitar una ventana de contexto muy grande siempre y cuando podamos retomar desde engram y lo que se ha modificado en el archivo odd del repo, cierto?" Se agrega la bitácora de ejecución a Engram (`odd/kyra-foundation/ledger`) porque vive en `.superpowers/` (ignorada por git) y guarda decisiones, menores diferidos y avisos entre tareas.
- **Cómo retomar:** `mem_search` "odd/kyra-foundation/tasks" y "odd/kyra-foundation/ledger" → leer este archivo y `.superpowers/sdd/2026-12-14-kyra-plan-1-foundation/progress.md` → `git log` de `FEATURE-Kyra_foundation` (git manda sobre la memoria) → seguir con superpowers:subagent-driven-development.
- **L12 (2026-12-14):** T3 hecha: historial en pedazos de 1 MiB + `ReplayEnd` (plan T5–T7 actualizado, 677d79c), desuscripción al cerrar, suscripciones con tope, avisos fuera del bloqueo. Autor: "Hay que ir marcando en la bitácora coo en engram los avances, sino perdemos contexto de eso".
- **L13 (2026-12-14):** T4 hecha. La revisión encontró que, si el daemon se reinicia, el primer cambio borraba el registro de las sesiones que murieron (justo lo que pide S3); ahora al arrancar se guarda como `sessions.prev.json` (0600), y un archivo vacío nunca pisa una copia con sesiones. El plan de retomar agentes debe leer ese archivo.
- **L14 (2026-12-14):** T5 hecha. La revisión encontró que la app aceptaba una variable de entorno para elegir qué binario arrancar como daemon (cualquiera con acceso al entorno podía hacer que Kyra arrancara otro programa con sus permisos de macOS): ahora solo en builds de desarrollo. También: cerrar una pestaña no soltaba su conexión (nuevo `session_detach`), CSP estricta, log 0600.
- **L15 (2026-12-14):** T6 hecha. La revisión encontró que cerrar una pestaña mientras se reconectaba dejaba una conexión colgada que podía congelar la misma sesión al reabrirla; ahora la terminal revisa si sigue abierta antes de reconectarse. Además, la limpieza de pantalla va en la cola de escritura (S2) y refrescar la lista no esconde carriles nuevos. La prueba a mano (vim, htop, claude) se hace con el autor junto con la de T7.
- **L16 (2026-12-14):** T7 hecha. Cambio al plan: al reabrir no se baja el historial de cada sesión dos veces (cada terminal lo pide al conectarse). La revisión encontró que al reabrir se cargaban todas las terminales de golpe, aunque estuvieran en pestañas ocultas (choca con S4); ahora solo carga la pestaña activa y las demás al darles clic. Queda para otra rebanada: si el proceso de sesiones no arranca, Kyra se cierra sin ventana ni error (S3).
- **L17 (2026-12-14):** T8, parte 1: script `scripts/measure-ram.sh`. Los procesos de la ventana (WebKit) no cuelgan de Kyra, así que se atribuyen por el pid responsable que da macOS; la revisión encontró que el script se moría sin avisar si faltaba el proceso de sesiones, y que con `tauri dev` la ventana podría medirse en 0 (ahora avisa). Primer dato: VS Code con el repo de Kyra abierto, 574 MB.
- **L18 (2026-12-14, autor, verbatim):** "Lo que si veo es que no hemos configurado accesos con teclado, así que no pasa nada. Luego vemos eso, de momento vamos super bien". Atajos de teclado: fuera de este feature, quedan para después. El autor ya usa Claude Code dentro de una terminal de Kyra; la prueba a mano de T6+T7 sigue en curso, primero con la instancia aparte (`KYRA_HOME=/tmp/kyra-t7`).
- **L19 (2026-12-14):** Prueba a mano: cerrar la pestaña de una terminal no mata la sesión (el carril sigue "running"); al darle clic al carril se reabre con su salida reciente (captura del autor). Falta: cerrar Kyra del todo y reabrir.
- **L20 (2026-12-14):** La prueba a mano encontró un error: al reabrir Kyra salía `input: session_input: cannot connect to .../sessiond.sock: Connection refused (os error 61)`. Las sesiones sí sobrevivieron (esta misma sesión de Claude corría ahí y siguió viva). Causa: el historial que se vuelve a mostrar trae miles de preguntas de la terminal (4,183 consultas de posición del cursor `CSI 6n` en una sesión de Claude Code); xterm.js las responde todas por `onData` y Kyra mandaba cada respuesta como entrada, una conexión por respuesta, hasta llenar la cola del socket. Además, esas respuestas viejas se escribían en la sesión (choca con S2). Arreglo: la entrada se retiene hasta que xterm termina de dibujar el historial. Quedan anotados para después: una conexión nueva por cada tecla y el aviso `cannot set up connection: Invalid argument (os error 22)` del daemon, que sale cuando Kyra solo prueba si el socket responde.
- **Siguiente paso:** una sentada con el autor: prueba a mano de T6+T7 y las 4 mediciones de RAM; después, la revisión final de toda la rama.
