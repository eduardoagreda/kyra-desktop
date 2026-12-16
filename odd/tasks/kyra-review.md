# kyra-review

Objetivo: ver en vivo, por carril, los cambios de la rama junto al `.md` donde se decidieron (Plan 2, diseño v1 §9 paso 2).
Ramas: T1–T4 en `FEATURE-Kyra_review`; desde T5, una rama por tarea creada desde `main` (L27) · Entrega: **solo local**, merge a `main` con aprobación del autor · Runner: `cargo test --workspace` + `pnpm vitest run` + `pnpm check` (en `apps/desktop`).
Diseño aprobado: `docs/specs/2026-12-15-kyra-plan-2-review.md` (§ = sección) · Detalle técnico por tarea: `odd/tasks/kyra-review/plan.md`.

## Specs

- **S1 — Código y decisión juntos.** "en una vea el código y en otra el .md en lectura bien para ir guiandome de que se hizo en el código y de donde se tomo como decisión"
  Aceptación: §5.1. La revisión aparece sola con el primer cambio y se va cuando no queda ninguno; sin cambios, la terminal se ve completa. Cmd+D la oculta o la muestra, por carril (L34–L36). La terminal sigue viva y recibe lo que se teclea.
- **S2 — Toda la rama, en archivo completo.** "De hecho si voy con A, porque así veo los cambios completos en el script y puedo analizar si lo que se hace es lo mejor"
  Aceptación: §5.3. Contra la rama principal del repo; lo que no tiene commit va arriba; archivo completo con lo cambiado resaltado. Entero hasta 2 MB por archivo; más grande, solo los cambios con su contexto (L12).
- **S3 — Dos acomodos.** "Me gusta la B, también la C. Podríamos dejar ambas y activarlas en la configuración de Kyra. Por defecto la B"
  Aceptación: §5.1 y §5.6. B = "Side by side" (por defecto); C = "One at a time".
- **S4 — Configuración en el menú de Kyra.** "También podemos añadir el espacio de configuración a nivel opciones en Kyra (sobre la barra de estados)"
  Aceptación: §5.6. Kyra → Settings… en la barra de menús de macOS, con Cmd+,.
- **S5 — El worktree correcto.** "En el checkout principal y el agente crea el worktree, después de eso todo lo que tengo que hacer es dentro del worktree para revisar los cambios"
  Aceptación: §5.2. Kyra lo sigue sola si no hay duda; si la hay, avisa y el autor elige.
- **S6 — Documentos de los dos checkouts.** "podemos tenerlo en el worktree pero hay que pasarlo siempre a main por eso es que quedó en el checkout principal y los cambios en el worktree ya que los documentos no se envían al repositorio"
  Aceptación: §5.4. Se leen del disco aunque git los ignore; un documento, una entrada; marca "Not in main checkout yet"; Kyra no copia nada.
- **S7 — En vivo sin mover la lectura.** (diseño §5.5, aprobado por el autor; sin cita propia)
  Aceptación: se actualiza solo; la vista nunca salta; no estorba al `git` del agente; solo vigila el carril en pantalla, y nada con la revisión o la ventana ocultas (L36).
- **S8 — La app usa el git instalado.** "Sí, vamos con la app usando el git instalado"
  Aceptación: §4 y §5.5. Kyra es de solo lectura sobre los repos.
- **S9 — Sesiones perdidas en gris.** "Lo dejamos así de momento y lo generamos para el plan 2. Esto por que es una forma de retomar la información"
  Aceptación: §5.7. Solo lectura, con su carpeta y ×; se quedan hasta que el autor las quite.
- **S10 — Ligera.** "no quieero sobre saturar mi mac que sólo tiene 8 gb en ram"
  Aceptación: §3. Casos 1 y 3 de `docs/perf/ram-baseline.md` dentro de +15 %. Desde L36 la revisión está activa en el carril en pantalla, así que se mide con ella; con cambios a la vista se mide y registra aparte.
- **S11 — Pendientes menores del Plan 1.** (`kyra-foundation` L73)
  Aceptación: §5.8. Reiniciar el proceso de sesiones solo con permiso del autor: cierra sus terminales.

Fuera de este feature: editar o aceptar cambios, enlazar decisión con código (paso 5), choques entre carriles (paso 4), eventos del agente (paso 3), ramas apiladas.

## Tasks

| ID | Specs | Plan | Riesgo | Ruta | Estado | Commit |
|---|---|---|---|---|---|---|
| T1 | S5, S8 | Task 1: crate `kyra-gitdir` | none | delegada | hecha | `bc7af35` |
| T2 | S2, S8 | Task 2: git y lista de cambios | none | delegada | hecha; revisión nativa aprobada | `965d9e4`, `6fe6759` |
| T3 | S2 | Task 3: un archivo completo | none | delegada | hecha; revisión nativa aprobada | `c325440`, `335a575`, `d75c888`, `f166172`, `0dc0a7e`, `9b39256` |
| T3b | S2, S8 | Corregir los avisos de la revisión nativa y los menores de T2 y T3 | item 4 (procesos y esperas) | delegada | hecha; revisión nativa aprobada | `68a0873`, `e064507`, `0f0e8eb`, `eafed71`, `4e1cef2`, `5c5b08e`, `0b9b841`, `8ddd85a`, `75004de`, `7f5d0dc`, `373755e`, `b0b4eea` |
| T4 | S7, S8 | Task 4: vigilancia y comandos | item 4 (concurrencia) | delegada | hecha; revisión nativa aprobada | `0d017fe`, `5da1284`, `996b57f`, `3378f10`, `cbca8bf` |
| T5 | S2, S7 | Task 5: estado de la revisión | item 4 (orden asíncrono) | delegada | hecha; revisión nativa aprobada | `a8b65a1`, `a2f6716`, `692b03f`, `5cf92b5`, `9c9b518`, `3f56d37`, `4d972a9`, `020ac60`, `220dcd0`, `59509de` |
| T6 | S1, S2 | Task 6: revisión en pantalla | none | delegada | hecha; revisión nativa aprobada | `8e8a5a4`, `b2be33d`, `b5a33ca`, `b6cfc8b`, `7b546a1`, `ffcf730`, `e37dbf2`, `414f70a`, `b84fd55`, `3b8df5d`, `48b738d`, `36c5339`, `4352dce`, `5e72dd8`, `5365cd3`, `70af9b9`, `8448721` |
| T7 | S6 | Task 7: documentos de ambos checkouts | none | delegada | pendiente | |
| T8 | S1, S6 | Task 8: documentos en pantalla | item 2 (contenido no confiable en la webview) | delegada | pendiente | |
| T9 | S5 | Task 9: seguir el worktree | none | delegada | pendiente | |
| T10 | S3, S4 | Task 10: Settings y "One at a time" | item 1 (formato de preferencias guardadas) | delegada | pendiente | |
| T11 | S9 | Task 11: sesiones perdidas | none | delegada | pendiente | |
| T12 | S11 | Task 12: pendientes del Plan 1 | item 4 (matar y revivir procesos) | delegada | pendiente | |
| T13 | S10 | Task 13: RAM y prueba a mano | none | con el autor | pendiente | |

Pronóstico: ~3,500 líneas escritas. La integración es un merge local a `main` por partes: T1–T4 juntas y después una por tarea (L27).

## Log

- **L1 (2026-12-15, pedido original, verbatim):** "continuemos con el plan 2".
- **L2 (2026-12-15):** diseño acordado con el autor, con mockups. Elegido: toda la rama contra la principal (S2), acomodos B y C (S3), git instalado desde la app (S8). Descartados: panel a la derecha, librería de git en Rust, leer desde el proceso de sesiones.
- **L3 (2026-12-15):** medido: `icarus-api` tiene 22 worktrees, `simpli-2-router` 12 y `agents_worker` 6. En los tres git ignora `odd/`, y casi todos sus `.md` están en el checkout principal. Por eso los documentos se leen del disco y no de git (S6).
- **L4 (2026-12-15):** un revisor independiente encontró 8 ambigüedades en el diseño, resueltas en el documento. La principal: qué `.md` le toca a cada carril; se busca por número de SOL o por mención de la rama.
- **L5 (2026-12-15, autor, verbatim):** "Si, vamos con eso" (aprueba el diseño). Commit `ec6d573`.
- **L6 (2026-12-15):** plan escrito (`8e3cb5f`). Hallazgos al leer el código: Kyra abierta desde Finder no ve el git de Homebrew; una terminal oculta recibiría tamaño 0; `quit.ts` guarda solo sus dos campos y borraría preferencias nuevas. Los tres tienen prueba en el plan.
- **L7 (2026-12-15, autor, verbatim):** "Digo, nos falta que avancemos con el ODD, el paln como tal debería de convivir ahí". Se crea este documento y el plan pasa de `docs/superpowers/plans/` a `odd/tasks/kyra-review/plan.md`.
- **L8 (2026-12-15, autor, verbatim):** "subagentes". Cada tarea la implementa un subagente y otro la revisa antes de la siguiente; revisión de toda la rama al final. Base antes de empezar: 179 pruebas de Rust y 177 del front en verde.
- **L9 (2026-12-15):** T1 hecha y aprobada por su revisor, sin hallazgos bloqueantes. Revisión nativa: riesgo medio, no corresponde. Detalles menores anotados para la revisión final.
- **L10 (2026-12-15):** T2 hecha. Su revisor encontró que `git diff` reescribía el índice del repo (rompía S8) y otros problemas; corregidos en `6fe6759` y verificados por un segundo revisor. 26 pruebas propias; suite de Rust en verde.
- **L11 (2026-12-15, autor, verbatim):** "sí, dale con la revisión nativa". Riesgo nativo de T2: alto (ejecuta procesos). La revisión no pudo empezar: Gentle AI pide antes actualizar sus archivos (`gentle-ai sync`), que cambia la configuración global del autor; se le pregunta.
- **L12 (2026-12-15, autor, verbatim):** "dejémoslo en 2 mb, habrán archivos grandes como los de icarus-api o temporal de simpli-2-router, así que con un poco de olgura no pasa nada". El límite de archivo completo pasa de 1 MB a 2 MB, por archivo (S2, T3). Medido antes: el código versionado más grande de `icarus-api` pesa 335 KB y el de `simpli-2-router` 368 KB.
- **L13 (2026-12-15, autor, verbatim):** "Si, hay qye hacerlo" (actualizar Gentle AI, con copia previa de la configuración). Hecho; la revisión nativa quedó destrabada y se hará sobre T2 y T3 juntas, porque las correcciones de T3 cambian código de T2.
- **L14 (2026-12-15, autor, verbatim):** "Si vamos por muchas líneas de código, lo mejor será no revisar todo en una sóla pasada y ver la forma de dividir el commit para que no afecte en las revisiones nativas, RDD sólo acepta un máximo de 400 líneas en revision si se pasa a más tendríamos que hacer revisiones escalonadas". La revisión nativa se hace por tramos de hasta unas 400 líneas, pruebas incluidas. T2 y T3 suman 2,851 líneas en `f166172`. Desde T4, cada tarea se entrega en commits de ese tamaño. Comprobado: no aparece un tope fijo de líneas en la ayuda ni en las capacidades de Gentle AI, y ya ofreció iniciar una revisión más grande; el límite se adopta por decisión del autor.
- **L15 (2026-12-15, autor, verbatim):** "Sin problemas, las puedo confirmar el deber ser es que hagamos bien las peticiones. Incluso podemos hacer revisiones de un máximo de 800 líneas si las implementaciones no se cortan". El tope por tramo sube de 400 a 800 líneas cuando hace falta para no partir una implementación; cada tramo va completo, con sus pruebas.
- **L16 (2026-12-15):** T3 hecha tras cuatro rondas de corrección. La vista usa el emparejamiento que decide la lista y ya no detecta renombres por su cuenta. 269 pruebas de Rust en verde; 22,008 entradas al azar sin diferencias entre lista y vista. Aceptado: si `git diff` falla en el repo entero (por ejemplo, un filtro obligatorio sin instalar), vale §5.5: se conserva lo último leído y se avisa.
- **L17 (2026-12-15):** tramo 1 (ejecutar git, 305 líneas, `5015977` en la rama local `REVIEW-Kyra_review_slices`). Gentle AI lo evaluó de riesgo medio y no exigía revisión; se hace por pedido del autor, que la autorizó. En curso, con los enfoques de fallas y de lógica.
- **L18 (2026-12-15):** revisión nativa de T2 y T3 en 6 tramos (`5015977`, `df490d2`, `2aa524a`, `03d3abb`, `d48b213`, `3a5e2fe`), cada uno autorizado por el autor. Los tramos 1 a 5 quedaron aprobados, sin hallazgos que obliguen a corregir y con 30 avisos (algunos repetidos o ya cubiertos por otro tramo); el 6 está en revisión. El último tramo es idéntico a `9b39256` en `apps/desktop/src-tauri`.
- **L19 (2026-12-15, autor, verbatim):** "Que terminemos los 6 tramos vamos a implmentar todas las correcciones". Los avisos se corrigen antes de T4, no en la revisión final.
- **L20 (2026-12-15):** el tramo 6 quedó aprobado, con 2 avisos. Cerrada la revisión nativa de T2 y T3. Las correcciones van como T3b; el detalle, en `.superpowers/sdd/plan/task-3b-brief.md`.
- **L21 (2026-12-15):** los 28 puntos de T3b quedaron hechos, con una ronda de corrección (`68a0873` a `0b9b841`). 304 pruebas de Rust en verde. Revisión nativa en 5 tramos (`7f09c18`, `4d6091f`, `2adaca0`, `77a02a0`, `de9dbdf`), cada uno autorizado por el autor: aprobados, sin hallazgos que obliguen a corregir y con 16 avisos (12 puntos distintos). Cinco van en una última tanda chica.
- **L22 (2026-12-15, autor, verbatim):** "Pues me gustaría que se arreglen de una vez, a excepción del error en un archivo extremo". Se corrigen también: la espera de más al terminar git, la lista entera que falla por un archivo que git no puede comparar, y la falta de lista en clones parciales. Reemplaza lo aceptado en L16 para esos casos. Queda fuera el archivo reemplazado por una carpeta con decenas de miles de archivos.
- **L23 (2026-12-15, autor, verbatim):** "sí, generemos el Kyra.app de prueba después de la tarea 8, poque si me gustaría ir viendo también el documento .md". Al cerrar T8 se genera un `Kyra.app` de prueba; el definitivo sigue en T13. Se pide permiso antes de reemplazar el de `/Applications` y antes de reiniciar el servicio de sesiones.
- **L24 (2026-12-15, autor, verbatim):** "Perdón en la 9...". Corrige L23: el `Kyra.app` de prueba se genera al cerrar T9, para probar el flujo completo con el worktree que crea el agente.
- **L25 (2026-12-15, autor, verbatim):** "Si, me parece bien las notificaciones en el plan 3". Acordado para el Plan 3, fuera de este: cuando un agente espera respuesta, marca en su carril siempre; si Kyra no está al frente, notificación de macOS y número en el ícono del Dock; sin sonido por defecto, activable en la configuración.
- **L26 (2026-12-15):** T3b cerrada. La última tanda (`8ddd85a` a `b0b4eea`) fue aprobada por su revisor y por la revisión nativa en 3 tramos (`63f0187`, `3831803`, `31fbd57`), cada uno autorizado por el autor. 321 pruebas de Rust en verde. Para la revisión final quedan menores: un `git reset` en medio de una lectura puede omitir un binario hasta la siguiente, y los dos avisos del último tramo sobre los límites de tiempo.
- **L27 (2026-12-15, autor, verbatim):** "Que terminemos dicha tarea, vamos a hacer la integración de las tareas 1-4 a main, y abriremos la tarea 5 desde una nueva rama en main para que no sean integraciones grandes o pesadas por tarea". El `Kyra.app` de prueba se genera desde `main` al integrar T9: "eso se hace hasta que integremos la tarea 9 en main".
- **L28 (2026-12-15):** T4 cerrada. Su revisor encontró que los archivos exceptuados dentro de una carpeta `dir/*` del `.gitignore` nunca avisaban; corregido en `3378f10`. La revisión del conjunto T1–T4 confirmó que el Kyra actual no cambia y pidió un arreglo antes de integrar: la base de la comparación era la palabra `HEAD` en lugar de un commit, y un archivo abierto no podía saber que quedó desactualizado. Se corrigió en `cbca8bf` junto con los avisos de la revisión nativa y la lectura de `.git/config`, que ahora se rechaza. Revisión nativa aprobada en 4 tramos (`47e0b97`, `ac264af`, `84b2d4a`, `dc21703`), cada uno autorizado por el autor. 360 pruebas de Rust en verde.
- **L29 (2026-12-15):** la misma revisión señaló ajustes para T5, T7 y T9, ya escritos en el plan; T8 hereda los de T7. Pasan a T9 los enlaces relativos de worktrees, los worktrees de un repo bare y un `.git` interno roto.
- **L30 (2026-12-15):** T1–T4 integradas en `main` con un merge local (`2f7fba8`). T5 en `FEATURE-Kyra_review_controller`.
- **L31 (2026-12-15):** T5 cerrada. Su revisor encontró que la vista saltaba cuando una misma actualización traía ediciones arriba y abajo de lo que se lee: la regla del plan (el mismo texto más cercano) confundía líneas repetidas. Ahora las líneas se alinean; en los últimos 150 commits las líneas mal ubicadas bajaron de 3,994 a 157 de 92,224. Revisión nativa aprobada en 2 tramos (`940f15d`, `07d1fa4`), cada uno autorizado por el autor. 256 pruebas de interfaz y 360 de Rust en verde. Pasan a T6 tres mejoras de pruebas.
- **L32 (2026-12-15, autor, verbatim):** "sí, haz el merge de cada tarea al cerrarla". Cada tarea cerrada (revisor y revisión nativa aprobados, pruebas en verde) se integra a `main` con un merge local sin volver a preguntar. Crear o reemplazar el `Kyra.app` y reiniciar el servicio de sesiones siguen pidiendo permiso aparte.
- **L33 (2026-12-15, autor, verbatim):** "Si me gustó lo que ví en las imagenes". Aprueba el aspecto de la pantalla de T6, visto en capturas.
- **L34 (2026-12-15, autor, verbatim):** "Sólo cuando no hay código generado no me gusta que se vean las divisiones entre código, texto del .md y el terminal con claude"; y al ver la primera versión: "No me parece, sino tiene cambios se recoré el terminal, y diga no changes, porque sino hay cambios debería de verse el terminal como siempre". Sin cambios, la revisión no ocupa lugar.
- **L35 (2026-12-15, autor, verbatim):** "Y si sí hay cambios, debería de verse como se muestra en con changes".
- **L36 (2026-12-15, autor, verbatim):** "Porque en sí, lo de cmd+r lo veo más o menos, ya que para mi significa que está recargando o refrescando la pantalla"; y sobre la propuesta: "sí, que aparezca solo y con Cmd+D para ocultarlo y abrirlo en dado caso que hayan cambios que oculté y no terminé de revisar". Cmd+D reemplaza a Cmd+R, y la revisión queda activa desde el principio en cada carril. Cambia S1, S7 y S10.
- **L37 (2026-12-15):** T6 cerrada, con cuatro rondas de corrección y aprobada por su revisor en `8448721`. El único hallazgo importante: al cambiar de archivo y cerrar la revisión, el teclado no volvía a la terminal. El color usa Shiki en un proceso aparte (Web Worker), porque cargarlo en la página la trababa unos 600 ms. La lista dibuja solo los archivos visibles: con 20,000 archivos, abrirla pasó de 2,094 a 35 ms. El autor probó Cmd+D a mano en una Kyra de prueba: "Si logré apretar cmd+D y funcionó". Revisión nativa en 6 tramos (`0e23b26`, `eea1d05`, `425993a`, `5e16dbc`, `51fd88a`, `6a98fd8`), cada uno autorizado por el autor: aprobados, sin hallazgos que obliguen a corregir; los avisos que pedían un cambio se corrigieron en la misma tarea, salvo uno que pasa a T8 (si git tarda mucho en la primera lectura, Cmd+D no muestra nada hasta que responde). 349 pruebas de interfaz y 361 de Rust en verde. Para la revisión final: copiar un tramo más largo que lo dibujado copia solo lo visible; al reabrir Kyra, la terminal puede cambiar de tamaño dos veces; tras pasar a otro repo, la lista anterior se ve hasta que git responde; cancelar el diálogo de salir deja el teclado sin destino (ya era así).
- **L38 (2026-12-15, autor, verbatim):** "Le agreguemos a Kyra de /Aplications lo más nuevo". Instalada antes de tiempo con el código de `9619aef`; la app de prueba posterior a T9 sigue en pie.
- **L39 (2026-12-15, autor, verbatim):** "Por cierto, los acentos no se ven bien se ven oscuros como si la letra con acento no estuviese  (pasa en ocasiones y muy raro)"; y sobre el orden: "sí, resolvamos los acentos antes de la tarea 7, pero lo hacemos mañana".
- **L40 (2026-12-16):** Acentos: causa encontrada y corregida en `FIX-Kyra_lost_accents`. Cmd+←, Cmd+↑ (también con Shift) y el clic derecho mueven el cursor del textarea oculto de xterm sin que xterm lo sepa; WebKit inserta la letra ahí y xterm lee el final, donde hay un espacio guardado como U+00A0. Reproducido en un WKWebView real con las mismas dos palabras del mensaje del autor (`m\xa0s`, `deber\xa0a`): 6 de 86 casos fallaban, 0 con el arreglo.
- **Siguiente paso:** T7, en una rama nueva desde `main`. Antes de T8, preguntar al autor si la revisión también aparece cuando hay un `.md` para leer y todavía no cambió código. Al integrar T9, el `Kyra.app` de prueba.
