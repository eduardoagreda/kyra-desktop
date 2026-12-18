# Cambios

Cada versión tiene aquí su sección. Cuando cambia el número del medio o el primero de la versión, Kyra muestra una vez
lo que cambió desde la última versión que abriste. Un cambio solo del último número no muestra nada.

## 0.2.0

### Revisa lo que cambian tus agentes, junto a su terminal

- Cada carril tiene su revisión desde el inicio: los cambios de la rama junto a la terminal, el archivo que abres y
  los archivos que cambiaron desde que los leíste. **Cmd+D** la oculta o la muestra.
- Marca toda la revisión como leída con un botón; los cambios que lleguen después vuelven a aparecer solos.
- La revisión dice cuántos archivos cambiaron y si la rama ya está en `main`.
- Cuando el agente crea un worktree, la revisión lo sigue. También puedes elegir qué checkout revisa un carril.

### Los documentos junto al código

- El documento de decisiones del carril se muestra junto a sus cambios, con diagramas, tablas e imágenes dibujados
  como deben verse.
- La documentación que el repositorio versiona está en un árbol: sobre el documento, a su lado o en la columna
  izquierda.
- Sigue una incidencia (una SOL) desde su documento hasta su código en cada repositorio que toca, y mira las
  capturas y los videos que dejaron sus pruebas de punta a punta.
- Los documentos grandes abren al instante: primero lo que está en pantalla y el resto en segundo plano.

### Carriles

- Cada carril dice si su agente está trabajando, terminó o te necesita, con la marca del agente (Claude, Codex).
- Unos íconos dicen qué muestra cada carril, o una línea con ellos, según lo que elijas en Configuración.
- El carril en pantalla va en negrita; un clic en él te devuelve a su terminal.
- Kyra te avisa cuando el trabajo ocurre en otro repositorio, y puedes revisarlo desde el mismo carril.
- Las terminales que el servicio de sesiones perdió vuelven como carriles grises de solo lectura.

### Configuración y la ventana

- Un diálogo de Configuración: disposición de la revisión, dónde va el árbol de documentos, qué muestra cada carril y
  las preguntas al salir.
- Una opacidad de la ventana del 30% al 100% que deja ver el escritorio con un efecto de vidrio, también detrás de
  la terminal.

### Linux

- Kyra compila y funciona en Linux, con un paquete para Arch. Ahí los atajos usan Ctrl+Shift, así la terminal
  conserva sus teclas.

## 0.1.0

La base: terminales para agentes de código que sobreviven al cerrar la ventana.

- Un servicio de sesiones mantiene cada terminal en marcha cuando Kyra se cierra, y Kyra vuelve a conectarse a
  ellas al abrir.
- Carriles a la izquierda, uno por terminal, con su carpeta, rama de git y worktree, y el programa al frente.
- Un campo de carpeta con sugerencias para abrir una terminal en cualquier lugar (**Cmd+T**).
- Al salir pregunta antes, y puede detener los agentes para liberar memoria.
