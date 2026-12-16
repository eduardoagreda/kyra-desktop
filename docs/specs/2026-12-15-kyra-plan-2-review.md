# Kyra Plan 2 — Revisión en vivo: código y decisiones

**Estado:** aprobado por el autor (2026-12-15) · **Fecha:** 2026-12-15 · **Base:** paso 2 de `2026-12-14-kyra-design.md` (§9)

Lo marcado **(autor)** lo decidió el autor. Lo marcado **(diseñador)** es una propuesta que el autor puede corregir.

## 1. Intención

El autor trabaja en la terminal y los agentes escriben casi todo. Quiere ver, mientras sucede, qué cambió en el código y
de qué decisión salió, para juzgar si lo que se hizo es lo mejor:

- "ir guiandome de que se hizo en el código y de donde se tomo como decisión" (L28).
- "así veo los cambios completos en el script y puedo analizar si lo que se hace es lo mejor" (2026-12-15).

Hoy Kyra muestra los carriles y la terminal, pero no lee diffs ni documentos.

### Cómo trabaja el autor

1. Abre `claude` en el checkout principal del repo.
2. El agente crea un worktree. Desde ahí, todo lo que el autor revisa está en ese worktree.
3. Los documentos del flujo (`odd/`) no se envían al repositorio. Pueden escribirse en el worktree, pero siempre hay que
   pasarlos al checkout principal.

Medido el 2026-12-15: `icarus-api` tiene 22 worktrees, `simpli-2-router` 12 y `agents_worker` 6. En los tres, git ignora
`odd/`, y casi todos sus `.md` están en el checkout principal.

## 2. Metas, no-metas y anti-metas

**Metas**
1. Ver todos los cambios de la rama de un carril, en archivo completo y con lo cambiado resaltado.
2. Ver al lado el `.md` del flujo, renderizado (Markdown y Mermaid).
3. Que ambos se actualicen solos mientras el agente trabaja.
4. Revisar el worktree correcto sin tener que buscarlo.
5. Elegir entre dos acomodos desde la configuración de Kyra.
6. Ver como carriles grises las sesiones que se perdieron.
7. Cerrar los tres pendientes menores del proceso de sesiones que dejó el Plan 1.

**No-metas**
- Editar, aceptar o rechazar cambios. Al agente se le responde escribiendo en la terminal.
- Enlazar automáticamente cada decisión con su código (paso 5 del diseño v1).
- Avisar cuando dos carriles tocan el mismo archivo (paso 4).
- Saber qué agente escribió qué, o si está trabajando (paso 3, eventos del agente).
- Copiar documentos entre el worktree y el checkout principal, hacer `git fetch` o cualquier otra escritura en un repo.
- Comparar contra una rama distinta de la principal (ramas apiladas).

**Anti-metas** (fracaso aunque funcione)
- La vista salta a otro archivo, o pierde la posición, mientras el autor lee.
- La revisión sale vacía o muestra el trabajo de otro carril sin decirlo.
- Kyra estorba al `git` del agente.
- La terminal deja de recibir lo que se teclea, o lo recibe cambiado.
- La RAM sube respecto de la línea base aunque nunca se abra la revisión.

## 3. Restricciones

- Stack actual: Tauri 2, Svelte 5, TypeScript y Rust. Solo macOS.
- Kyra es de solo lectura sobre los repos.
- El contenido de los archivos nunca va a los logs de Kyra.
- Presupuesto de RAM: `docs/perf/ram-baseline.md`. Los casos 1 y 3 no pueden pasar del valor registrado más 15 %.
  Se miden en un checkout sin cambios. Lo que quede en memoria tras ver la revisión y ocultarla se mide y se registra aparte; no
  justifica una segunda ventana web **(diseñador)**.
- La UI va en inglés; los identificadores y comentarios, también.
- Reiniciar el proceso de sesiones cierra las terminales del autor: se pregunta antes de hacerlo.

## 4. Enfoques

| Enfoque | A favor | En contra | Veredicto |
|---|---|---|---|
| **La app usa el `git` instalado** | Trabaja solo con la revisión abierta; los diffs coinciden con los de la terminal. | Lanza procesos cortos en cada actualización. | **Elegido (autor)** |
| La app usa una librería de git en Rust | No lanza procesos. | Dependencia grande; puede no respetar igual la configuración de git. | Descartado |
| El proceso de sesiones lee y vigila | Registraría cambios con Kyra cerrada. | RAM permanente en una Mac de 8 GB; actualizarlo cierra las terminales. | Descartado |

Lo ocurrido con Kyra cerrada no se pierde: al abrir la revisión se compara otra vez contra la rama principal.

## 5. Comportamiento

### 5.1 Abrir la revisión y acomodos

- La revisión **aparece sola** con el primer cambio del carril mostrado y se va sola un segundo después de que no queda
  ninguno. Sin cambios, la terminal se ve completa, como siempre **(autor)**.
- **View → Review**, con Cmd+D, la oculta o la vuelve a mostrar **(autor)**. Oculta, no reaparece sola aunque lleguen
  cambios nuevos. Si no hay nada que mostrar, Cmd+D da un aviso breve sobre la terminal, sin recortarla
  **(diseñador)**.
- **Side by side** (por defecto, **autor**): código y `.md` lado a lado; la terminal baja a una franja inferior.
- **One at a time** (opcional, **autor**): Terminal, Code y Docs ocupan todo el espacio por turnos.
- Los dos acomodos usan los mismos paneles. Cambiar de uno a otro conserva el archivo, el documento y la posición.
- En ambos, la terminal es la misma sesión viva: no se vuelve a conectar ni pierde su historial.
- Que la revisión aparezca o se abra no le quita el foco a la terminal **(diseñador)**.
- La revisión se oculta y se muestra **por carril**. Al volver a un carril que la tenía a la vista, aparece como estaba: mismo
  archivo, mismo documento y misma posición. Dura mientras Kyra esté abierta **(diseñador)**.
- Las divisiones se pueden arrastrar y Kyra recuerda su tamaño. La franja de la terminal nunca baja de 8 filas
  **(diseñador)**.
- Si el área de revisión mide menos de 900 px de ancho, se usa "One at a time" hasta que haya espacio, sin cambiar la
  preferencia. La ventana inicial pasa de 800×600 a 1280×800 **(diseñador)**.

```
┌ lanes ──────┬ Changes vs main ──── +42 ┬ kyra-foundation.md ───┐
│ ● kyra      │ Uncommitted              │ Log                   │
│   FIX-Close │   odd/…foundation.md  +1 │ L74 "veo un error…"   │
│   claude    │ Committed on this branch │ Causa: …              │
│ ● icarus-api│ ▸ workspace.ts       +12 │ Arreglo: 4c5742b      │
│   main      ├──────────────────────────┤                       │
│ ○ router    │ 80 + /** A refused …     │                       │
│   lost      │ 81   async function kill │                       │
│             ├──────────────────────────┴───────────────────────┤
│             │ > revisa también el caso de Cmd+W dos veces▌      │
└─────────────┴──────────────────────────────────────────────────┘
```

### 5.2 Qué worktree se revisa

Cada carril revisa un checkout. Se decide en este orden:

1. El que el autor eligió a mano en el selector, aunque sea el checkout principal.
2. El worktree que Kyra siguió sola.
3. El checkout donde está la terminal ahora (`live_cwd`).

**Seguir sola (autor).** Mientras Kyra está visible, al refrescar la lista de carriles también mira los worktrees de los
repos que tienen carriles. Compara contra los que ya conocía, que guarda en disco:

- La primera vez que ve un repo solo toma nota; no sigue nada.
- Aparece **un** worktree nuevo y el repo tiene **un solo** carril con agente (`claude` o `codex` en primer plano): ese
  carril lo sigue.
- Hay varios carriles con agente, o aparecen varios worktrees a la vez: no adivina. Muestra un aviso y marca los nuevos
  en el selector.
- El carril ya revisa un worktree enlazado, por cualquiera de las tres vías: no se mueve; el nuevo solo queda marcado.
- El autor eligió un checkout a mano: no se mueve; el nuevo solo queda marcado.
- La revisión está abierta con un archivo o documento en pantalla: no cambia de golpe. Muestra "New worktree: <nombre>"
  con un botón para pasar a él. Si está cerrada o vacía, cambia sola **(diseñador)**.
- El worktree revisado se borra: el carril vuelve al checkout donde está la terminal y Kyra lo dice en la revisión.

**Selector.** Lista los worktrees del repo, primero los de actividad más reciente, con su nombre y rama. Incluye el
checkout principal. Una opción "Follow terminal" borra la elección manual y el seguimiento **(diseñador)**.

La elección y el seguimiento valen para el repo donde se hicieron. Si la terminal pasa a otro repo, se revisa el checkout
donde está; si vuelve, se recupera la elección **(diseñador)**.

El carril muestra el worktree que revisa cuando no es el mismo donde está su terminal. La elección se guarda por sesión
y sobrevive a cerrar Kyra; se borra al quitar el carril.

Fuera de un repo, la revisión dice "Not a git repository" y no muestra cambios.

### 5.3 Código

**Contra qué se compara (autor: toda la rama).** Desde el punto donde la rama se separó de la rama principal hasta lo que
hay en disco, incluidos los archivos nuevos sin agregar a git.

- La rama principal es la que indica `origin/HEAD`. Si no existe, la primera que haya entre `origin/main`,
  `origin/master`, `main` y `master`.
- El encabezado dice contra qué se compara, por ejemplo "Changes vs origin/main".
- En la propia rama principal se compara contra su versión de `origin`. Sin remoto, solo se ve lo que no tiene commit.
- Si no hay rama principal identificable, solo se ve lo que no tiene commit y el encabezado lo dice.

**Lista de archivos.** Dos grupos: "Uncommitted" arriba y "Committed on this branch" abajo. Un archivo con commits y con
cambios sin commit aparece una sola vez, arriba. Cada uno muestra líneas agregadas y quitadas respecto de la rama
principal, y si es nuevo, borrado o renombrado.

**Archivo.** Se ve **completo**, con las líneas agregadas en verde y las quitadas en rojo en su lugar **(diseñador, a
partir de "los cambios completos en el script")**. Al abrirlo, la vista va al primer cambio, y hay controles para saltar
al cambio anterior y al siguiente. Lleva coloreado de sintaxis, que se carga solo al usarlo **(diseñador)**.

- Un archivo borrado se ve completo en rojo.
- Un binario dice "Binary file" y no se muestra.
- Un archivo de más de 2 MB muestra solo los cambios con su contexto, y lo dice.
- Los archivos largos se dibujan por partes.

### 5.4 Documentos `.md`

**De dónde salen.** Se leen del disco, porque git no reporta los ignorados:

- `odd/` y `docs/`, en el checkout revisado **y** en el checkout principal, los ignore git o no;
- además, cualquier `.md` que cambie en la rama.

**Un documento, una entrada (diseñador).** Si la misma ruta existe en los dos checkouts, se muestra una vez, con la
versión modificada más recientemente. La entrada dice de qué checkout viene. Si el documento está ignorado por git y la
copia del worktree falta en el principal o es más nueva y distinta, lleva la marca **"Not in main checkout yet"**. Kyra
no copia nada.

**Cuál se abre (diseñador).** El checkout principal guarda los documentos de todas las tareas, así que el más reciente puede
ser de otro carril. Kyra busca el que corresponde, en este orden:

1. Los que nombran la rama o el worktree en sus primeras 15 líneas, o comparten el número de SOL con ellos
   (`sol-8000-sso-lookup` ↔ `odd/tasks/sol-8000-sso-user-lookup.md`). Si hay varios, el más reciente.
2. Si ninguno corresponde, el más reciente del repo, con el aviso "Latest in this repo, may belong to another lane".

El autor puede elegir otro, y el carril recuerda esa elección mientras Kyra esté abierta. Medido el 2026-12-15: los
primeros renglones mencionan rama o worktree en 39 de 48 documentos de los tres repos.

**Qué cuenta como reciente (diseñador).** Crear un worktree le pone fecha nueva a todos sus archivos. Por eso un documento que
git versiona solo cuenta como reciente si cambió en la rama. Los ignorados usan su fecha de modificación, y dos copias
con el mismo contenido cuentan como una.

**Qué se resalta.** En los que git versiona, lo que cambió contra la rama principal. En los ignorados no hay versión
previa en git: si hay copia en los dos checkouts, se resalta la diferencia entre ambas; si no, lo que cambió **desde que
se abrió por primera vez la revisión de ese carril**. Esa referencia se guarda en memoria mientras Kyra esté abierta, así
que cambiar de carril o de app no la pierde. El resaltado es por bloque (párrafo, elemento
de lista, tabla), no por palabra.

**Render.** Markdown con tablas, listas de tareas, bloques de código y Mermaid. Mermaid se carga solo si el documento lo
usa; un diagrama inválido muestra su texto y el error. El HTML incrustado se muestra como texto, nunca se ejecuta. No se
cargan imágenes remotas. Los enlaces web se abren en el navegador y los enlaces a otro `.md` de la lista se abren ahí
mismo. La política de seguridad actual (CSP) no se afloja para scripts.

### 5.5 Actualización en vivo

- Solo con la revisión abierta y Kyra visible se vigilan el checkout revisado y las carpetas de documentos. Al cerrarla,
  ocultarla o cambiar de carril se deja de vigilar. Al volver, se lee todo de nuevo.
- Los cambios seguidos se agrupan: nunca hay dos lecturas de git a la vez para la misma revisión.
- Se ignoran las carpetas que git ignora (`node_modules`, `target`…), salvo `odd/` y `docs/`.
- También cuenta un commit, un cambio de rama o un rebase.
- **La vista nunca se mueve sola.** Si cambia el archivo abierto, se actualiza y conserva la posición de lectura. Si
  cambia otro, se marca en la lista hasta que se abra. Lo mismo vale para los documentos.
- Si el archivo abierto deja de tener cambios o desaparece, se queda en pantalla con un aviso hasta elegir otro.
- Si git falla, se conserva lo último que se leyó, con un mensaje entendible y sin detalles internos.

**Convivencia con el agente.** Git se ejecuta sin tomar locks opcionales (`--no-optional-locks`), sin herramientas
externas de diff (`--no-ext-diff`, `--no-textconv`), sin pedir datos por consola y con límite de tiempo.

### 5.6 Configuración

**Kyra → Settings…** en la barra de menús de macOS, con Cmd+, **(autor)**. Abre un diálogo dentro de Kyra con:

- **Review layout:** "Side by side" (por defecto) o "One at a time".
- **Ask before quitting** y **Stop agents when quitting:** las preferencias que hoy solo se guardan desde el diálogo de
  Cmd+Q. Así se puede volver a activar ese aviso **(diseñador)**.

Los cambios se aplican y guardan al momento, en el archivo de preferencias que ya existe. Un archivo anterior, sin los
campos nuevos, conserva sus valores.

### 5.7 Sesiones perdidas (L48)

- Al abrir Kyra, las sesiones de `sessions.prev.json` que estaban corriendo y que el proceso de sesiones ya no tiene
  aparecen como carriles grises "lost".
- Muestran la carpeta donde se abrieron, son de solo lectura y se quitan con ×. Su pantalla no se guardó, y el carril lo
  dice.
- Se quedan hasta que el autor las quite, aunque el proceso de sesiones se reinicie varias veces. Como ese proceso
  reemplaza `sessions.prev.json` en cada arranque, la app guarda su propia lista acumulada.
- Quitar una es definitivo: no vuelve al reabrir Kyra.
- Las lee la app, no el proceso de sesiones, para no tener que reiniciarlo.
- Una sesión ya mostrada como "lost" por la recuperación automática no se duplica.
- Si el archivo falta o está dañado, no aparece nada y no hay error.

### 5.8 Pendientes menores del Plan 1 (L73)

1. `kill_hard` registra como error un proceso que ya terminó (ESRCH).
2. Un `wait()` con error deja `kill_hard` sin efecto.
3. `start_daemon` avisa de un reinicio aunque su proceso haya perdido el lock.

Los dos primeros están en el proceso de sesiones: se instalan cuando el autor acepte reiniciarlo.

## 6. Orden de entrega

Cada entrega se puede usar sola:

1. **Código:** revisión "Side by side" con la lista, el archivo completo y la actualización en vivo. El espacio del
   documento queda vacío.
2. **Documentos:** lectura en ambos checkouts, render y marcas.
3. **Worktrees:** selector y seguimiento.
4. **Configuración** y "One at a time".
5. **Sesiones perdidas.**
6. **Pendientes menores.**

## 7. Cómo se comprueba

- Pruebas con repos temporales reales: rama con commits y cambios sueltos, archivo sin agregar, borrado, renombrado,
  binario, sin remoto, `origin/HEAD` distinto de `main`, y worktree con `odd/` ignorado.
- Una prueba demuestra que leer una revisión no modifica el índice de git ni deja locks.
- Pruebas de las reglas de seguimiento de worktrees, una por caso del §5.2.
- Prueba de que un documento con HTML y scripts no ejecuta nada.
- Pruebas de qué documento se abre: coincidencia por rama, por SOL, varias coincidencias, ninguna, y worktree recién
  creado con `docs/` versionado.
- RAM: se repiten los casos 1 y 3 con la ventana nueva de 1280×800, y se agrega un caso "revisión abierta en `icarus-api`" que queda como línea base.
- Prueba a mano del autor con la app instalada: `claude` en el checkout principal, el agente crea un worktree, y el
  código y su decisión se ven sin elegir nada.

## 8. A criterio de quien construya

- Las librerías de vigilancia de archivos, Markdown, Mermaid y coloreado, dentro del presupuesto de RAM.
- El formato de los mensajes entre Rust y la UI, y los módulos.
- Los tiempos de agrupación de cambios y de espera de git.
- Dónde guarda la app las elecciones de worktree, los worktrees conocidos y la lista de sesiones perdidas.
- Los textos exactos y los detalles visuales, con la paleta actual.
