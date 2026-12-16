# kyra-linux

Objetivo: que Kyra compile, funcione y se instale en Linux, sin cambiar nada en macOS.
Rama: `FEATURE-Kyra_linux` desde `main`. Entrega: merge local a `main`, sin push. Pruebas: `cargo test`, `pnpm vitest run`, `pnpm check`; en Linux, dentro de un Ubuntu 24.04 de OrbStack.

## Specs

- **S1** "que Kyra pueda compilarse con Linux": el workspace compila y sus pruebas rápidas pasan en Ubuntu 24.04.
- **S2** En Linux, Kyra sabe la carpeta de cada terminal, qué programa tiene delante (`claude`, `codex`) y cuánta memoria usa, leyendo `/proc`.
- **S3** Abrir enlaces, encontrar git y las carpetas de datos siguen las costumbres de Linux (`xdg-open`, `PATH`, XDG).
- **S4** En Linux los atajos son Ctrl+Shift y la misma letra (T, W, L, D, Q), más Ctrl+Shift+C y Ctrl+Shift+V para copiar y pegar; ninguno pisa una tecla de la terminal. En macOS quedan igual.
- **S5** La revisión en vivo funciona con el límite de carpetas vigiladas de Linux, o dice que no puede.
- **S6** Un paquete para Arch (`PKGBUILD`) con el servicio de sesiones dentro. Se entrega el archivo `.pkg.tar.zst` x86_64 ya armado, que se instala con `pacman -U`: lo prueba un compañero del autor, sin el repo. `.deb` y `.rpm` después; AppImage queda fuera: el servicio viviría en un montaje que desaparece al cerrar la app (supuesto, sin probar).
- **S7** En macOS todo sigue igual.

## Tasks

| ID | Specs | Qué | Riesgo | Ruta | Estado | Commit |
|---|---|---|---|---|---|---|
| L1 | S1 | Ubuntu de prueba y primera compilación: qué falla de verdad | none | inline | hecha | `2848416` |
| L2 | S2 | Procesos desde `/proc` | item 4 (a qué procesos se les manda una señal) | inline | hecha | `07ca45a` |
| L3 | S3 | Enlaces, git y carpetas | none | inline | hecha | `07ca45a`, `3ea91c9` |
| L4 | S4 | Atajos | item 3 | inline | hecha; vista en Arch con Wayland | `81656b5` |
| L5 | S5 | Vigilancia con inotify | item 4 | inline | hecha | `7409728` |
| L6 | S6 | Paquete para Arch (`PKGBUILD`) | item 5 | inline | hecha; paquete entregado al compañero | `6771622`, `4438579` |
| L7 | S1, S7 | Prueba en pantalla en Linux y suite en macOS | none | inline | en curso: falta la respuesta del compañero | |

## Log

- **L1 (2026-12-16, autor, verbatim):** "Hagamos de una vez la parte de integración con Linux por favor, en lo que pienso en que SOL vamos a probar lo de Kyra Test". Antes: "dime que tanto nos costaría el hecho de tener que hacer que Kyra pueda compilarse con Linux?"
- **L2 (2026-12-16, autor, verbatim):** "Este es la distro y el procesador: Garuda Linux con Hyprland y AMD Ryzen 7 5800H". Garuda se basa en Arch: no usa `.deb`, es x86_64, y Hyprland es Wayland en mosaico. S6 pasa de `.deb` a `PKGBUILD`. La prueba en pantalla tiene que cubrir Wayland, no solo X11.
- **L3 (2026-12-16):** en Ubuntu 24.04 ARM, `kyra-gitdir`, `kyra-protocol` y `kyra-sessiond` compilan y pasan sus pruebas. La app tenía un error de compilación (`siginfo_t::si_pid`), corregido.
- **L4 (2026-12-16, autor, verbatim):** "Sí, vamos con Ctrl+Shift en Linux" y "Y que queden igual en mi mac". El menú de Linux no lleva Undo, Redo ni Minimize: GTK tomaría Ctrl+Z, Ctrl+Y y Ctrl+M de la terminal.
- **L5 (2026-12-16, autor, verbatim):** "Porque no lo voy a probar yo, se lo compartiré a un compañero que usa linux yo tengo la Mac". Corrige L2: el equipo con Garuda es del compañero. Se comparte el archivo y no el repo.
- **L6 (2026-12-16):** en Linux la vigilancia avisaba también de cada lectura, y la revisión se habría recargado sin fin: corregido. `core.precomposeunicode` de un repo copiado de un Mac se obedecía en Linux: corregido (RED y GREEN en Ubuntu). Sin explicar aún: `a_clone_without_all_its_history_is_never_completed` falla con git 2.43; falta correrla con git 2.56.
- **L7 (2026-12-16):** visto en pantalla en Arch x86_64 con sway: carpetas, terminal, acentos, revisión, documento, mermaid y todos los atajos. Con 42.000 carpetas en `node_modules`, la vigilancia arranca en 0,9 s, suma 22 MB y avisa de un cambio en 0,3 s. Sin probar: AltGr y teclas muertas, y un Hyprland real.
- **L8 (2026-12-16):** RDD (554 líneas) aprobada. Sus tres avisos, corregidos: git se busca también en `PATH`, abrir un enlace no espera a que se cierre el navegador, y el paquete se arma desde el commit actual. El paquete `r305` que el autor ya compartió es anterior a esos arreglos y a T10, T11 y T12.
- **L9 (2026-12-16):** cierre del día. Los contenedores `kyra-linux` y `kyra-arch` quedan detenidos, no borrados. Sin comprobar en Linux: los arreglos de `3ea91c9`, T10, T11 y `b9a4f03`, y `a_clone_without_all_its_history_is_never_completed` con git 2.56 (la prueba se detuvo mientras compilaba).
- **Siguiente paso:** compilar `main` en `kyra-arch`, correr esa prueba, y armar un paquete nuevo con todo. Esperar la respuesta del compañero.
