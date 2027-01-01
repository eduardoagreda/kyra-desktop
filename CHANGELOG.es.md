# Cambios

Cada versión tiene aquí su sección. Cuando cambia el número del medio o el primero de la versión, Kyra muestra una vez
lo que cambió desde la última versión que abriste. Un cambio solo del último número no muestra nada.

## 0.9.0

Esta versión lleva Kyra a Windows, como prueba, y cambia atajos en Linux. En macOS nada cambia en cómo funciona Kyra,
salvo la corrección de abajo.

### Una corrección en todos los sistemas

- Después de un cambio en Configuración que no se pudo guardar, como con el disco lleno, al salir se hace lo que muestra
  la ventana, no lo que estaba elegido antes.

### Atajos en Windows y Linux

En Linux algunas teclas cambiaron. En Windows son estas desde el principio.

- Ctrl+T abre una terminal, Ctrl+, abre Configuración y Ctrl+Q sale. Ctrl+Shift+T, Ctrl+Shift+, y Ctrl+Shift+Q ya no.
- En una terminal, Ctrl+Shift+Q envía lo que antes enviaba Ctrl+Q, así que una salida pausada con Ctrl+S continúa.
- Ctrl+C copia lo seleccionado en una terminal y quita la selección. Sin nada seleccionado llega al programa, como
  antes.
- Ctrl+V pega. En una terminal, Ctrl+Shift+C y Ctrl+Shift+V siguen copiando y pegando.
- Ctrl+Shift+W cierra la terminal, Ctrl+Shift+L va a la carpeta y, en Linux, Ctrl+Shift+D muestra la revisión, como
  antes: una shell y los agentes usan Ctrl+W, Ctrl+L y Ctrl+D.
- En Linux, Ctrl+Z deshace en un campo de texto, y Ctrl+Shift+Z rehace. En una terminal Ctrl+Z llega al programa.
- En Linux, con una distribución que no es latina, Ctrl y una letra llegan al programa, según el lugar de la tecla.
- El menú del clic derecho, con su Recargar e Imprimir, solo se abre en una terminal, en un campo de texto y, en Linux,
  sobre texto seleccionado.

### Actualizar en Linux

- El servicio que mantiene tus terminales sigue corriendo durante una actualización, y esta versión lo cambia: con
  terminales abiertas, Kyra te avisa de que el servicio que corre es de otra versión, y reiniciarlo las cierra.

### Correcciones en Linux

- Una tecla del menú que se mantiene pulsada, como Ctrl+T, actúa una sola vez: ya no abre una terminal tras otra. Ctrl+V
  mantenido sigue pegando.
- La revisión de cambios ya no deja fuera por un momento un archivo binario que cambió mientras se hacía la lista.

### Kyra en Windows 11

- Cada release trae un instalador para Windows 11 en Intel y AMD, solo para tu cuenta: no pide administrador. No está
  firmado, así que Windows te advierte al abrirlo: el README dice qué es esa advertencia y cómo comprobar la descarga.
- Tus terminales siguen corriendo cuando la app se cierra, con Git Bash o PowerShell, como elijas en Configuración. Cada
  carril muestra el agente de su terminal y sigue la carpeta en la que estás.
- Si falta Git Bash, Kyra ofrece instalarlo.
- Una dirección web que muestra una terminal se abre en el navegador con Ctrl+clic.
- Todavía no en Windows: la revisión de cambios, los documentos que la acompañan y actualizar desde la propia app. Kyra
  te avisa de una versión nueva y abre su página: descargas el instalador y lo ejecutas. Antes dice que cierra Kyra y
  todas las terminales abiertas.
- Quitar Kyra deja lo que guardó, en `%LOCALAPPDATA%\Kyra`, y lo dice.

## 0.8.0

### Versiones de prueba

- En Configuración, Actualizaciones, puedes incluir las versiones de prueba: lo que todavía se está probando, antes de
  estar terminado. Está apagado hasta que lo enciendas, y pueden fallar.
- Encendido, Kyra te avisa de la más nueva. En una Kyra instalada con su `.deb`, "Descargar" abre su página. En una Mac,
  Kyra solo dice que existe: no las instala.
- La versión final se ofrece sobre las que la probaron. Si lo apagas, conservas la versión que tienes hasta que se
  publique una más nueva.

## 0.7.1

- Ctrl+C detiene un programa que imprime sin pausa. Mientras la terminal decía "Restaurando…", algo que un programa así
  puede mantener todo el tiempo que corre, la tecla se perdía.
- Mover el trackpad o la rueda de lado, o la rueda con Shift, llega al programa que sigue el ratón.
- Los emojis más nuevos, como 🫡, ocupan las dos celdas que la shell cuenta para ellos, y ya no se enciman con lo que
  sigue.

## 0.7.0

Esta versión es para Linux. En macOS nada cambia en cómo funciona Kyra.

### Kyra en Ubuntu

- Cada versión publicada trae un `.deb` para Ubuntu 24.04 o posterior, uno para Intel y AMD y otro para ARM. El README
  dice cómo instalarlo y cómo quitarlo.
- En una Kyra instalada con su `.deb`, el aviso de una versión nueva tiene "Descargar", que abre la página de esa
  versión. Tus terminales siguen abiertas mientras la instalas.

### Corregido en Linux

- Una letra con acento, o la `ñ`, llega a la terminal una sola vez, por rápido que escribas. Con el método de escritura
  de Ubuntu se repetían las letras anteriores.
- La tecla que pulsas justo después de una letra escrita con AltGr, como Enter tras `€`, llega a la terminal.
- Después de un clic en el carril que está en pantalla, lo que escribes va a su terminal.
- Ctrl+Shift+, abre Configuración.
- La barra de menú y sus menús son oscuros, como el resto de Kyra, y el escritorio ya no se ve a través de la barra.
- "Acerca de" dice la versión.

## 0.6.0

### Kyra sabe cuándo no hay internet

- Tras tres segundos sin conexión a internet, un aviso lo dice y se queda. Cuando la conexión vuelve, otro en verde lo
  dice y se va solo. Un wifi conectado a un router sin internet no se avisa.

### Una versión nueva se encuentra antes

- Kyra busca una versión nueva cuando se abre, cuando vuelve la conexión y cuando regresas a su ventana, como máximo una
  vez por hora. Antes buscaba al abrirse y una vez al día.
- Enter ya no cierra el aviso de una versión nueva, que puede aparecer mientras escribes. "Más tarde" y Esc sí.
- Ese aviso no se abre encima de una actualización en curso.

### Avisos

- Un aviso que se queda hasta que lo cierras ya no es el primero en irse cuando llegan varios juntos.

## 0.5.0

### Un documento, directo desde la terminal

- Cmd+clic en la ruta de un archivo Markdown en una terminal (Ctrl+clic en Linux) lo abre con formato, con la terminal
  debajo. Puede estar en cualquier carpeta de la computadora, dentro de un repositorio o no. Una ruta solo es un enlace
  cuando el archivo existe.
- Cmd+D (Ctrl+Shift+D en Linux) oculta el documento y lo vuelve a mostrar donde lo dejaste.
- Mientras está en pantalla, sigue lo que se escribe en el archivo. Un enlace a otro archivo Markdown abre ese otro.
- Un documento de otro repositorio dice de cuál es.

### Documentos sin marcas

- Los documentos ya no muestran en color lo que cambió en ellos: se leen como una guía, no se revisan como código. El
  código conserva sus colores, y sigue el punto de un documento que cambió desde la última vez que lo abriste.

## 0.4.0

### Una actualización que termina cuando tú dices

- Cada paso de una actualización queda en pantalla el tiempo suficiente para leerlo, también la firma.
- Con la versión nueva lista, Kyra avisa que se reiniciará en diez segundos y cuántas terminales cierra eso, con
  "Reiniciar ahora" y "Más tarde". Mientras algo esté en marcha en un carril, o un agente trabaje, no cuenta: te espera.
- Después de "Más tarde", la marca debajo de los carriles dice que la versión está lista y vuelve a mostrar el reinicio.
  Si antes cierras Kyra, la próxima vez que la abras se abre la versión nueva, sin preguntar. En ese momento se cierran
  tus terminales, con lo que tengan en marcha.
- A un agente que trabajó después de guardar lo que aprendió se le vuelve a pedir antes de un reinicio desde Kyra.

### Carriles que se vuelven a abrir

- Cada actualización reinicia el servicio de sesiones, así que nada sigue corriendo desde la versión reemplazada.
- Las terminales que estaban abiertas se vuelven a abrir en las carpetas en las que estaban, en vez de quedar en gris. Lo
  que corría en ellas termina y no se ejecuta otra vez: un carril que se abrió para ejecutar un programa vuelve como una
  terminal en su carpeta.

### Más seguro dejarla para después

- Una versión que espera se comprueba otra vez antes de instalarse: debe ser exactamente la que Kyra firmó. Si no se
  puede instalar, se intenta una sola vez, y Kyra se abre como estaba y lo dice.

Una actualización la lleva a cabo la versión que tienes, así que la que te trae a la 0.4.0 todavía no hace la pausa: se
reinicia en cuanto termina de instalarse. Tus terminales ya se vuelven a abrir después de ella.

## 0.3.2

- Antes de una actualización se le pide a cada agente que Kyra reconoce en tus carriles que guarde lo que aprendió.
  Hasta ahora solo se le podía pedir al del carril en pantalla: los demás dejaban la ventana trabada en "Guardando lo
  aprendido", parpadeando.
- Mientras guardan, y mientras avanza la actualización, Kyra queda libre para usarse: una tarjeta en la esquina dice cómo
  va cada agente y cada paso. Si se oculta, vuelve cuando te necesita y cuando empieza la instalación.
- Un agente al que no se le pudo pedir queda nombrado, se vuelve a intentar y ya no detiene la actualización: puedes
  continuar sin él.
- Una actualización que no completaste conserva lo que descargó, también si Kyra se cierra. El siguiente "Actualizar" a
  esa versión comprueba otra vez el paquete y lo usa; solo se descarga de nuevo si no pasa la comprobación.
- Ajustes está ordenado en tres pestañas, con los nombres y las opciones alineados. La marca de una versión disponible lo
  abre en la de actualizaciones.

Una actualización la lleva a cabo la versión que tienes, así que la que te trae a la 0.3.2 todavía va de la forma
anterior. Antes de pulsar "Actualizar", deja que los agentes de los demás carriles guarden y ciérralos; que quede uno como
máximo, en el carril en pantalla.

## 0.3.1

Nada cambia en cómo se ve ni en cómo funciona Kyra. La parte que habla con los conectores, que también usa Roshi-Dot,
permite que la app que la contiene use un conector por su cuenta; los agentes no pueden.

## 0.3.0

### Kyra se actualiza sola

- Kyra pregunta por su última versión publicada al abrir y una vez al día mientras sigue abierta. Cuando hay una más
  nueva, un aviso muestra las dos versiones y lo que trajo cada versión intermedia. Cerrarlo no decide nada: la versión
  sigue nombrada bajo los carriles y en Ajustes, donde la búsqueda se puede apagar o pedir.
- En un Mac con Apple Silicon, el aviso de una versión nueva tiene un botón "Actualizar". Kyra descarga la versión,
  comprueba que es la que publicó el proyecto, la firma para este Mac y la instala, y muestra esos cuatro pasos mientras
  avanzan. Ocultar el progreso deja un aviso que lo trae de vuelta; la actualización sigue.
- Antes de instalar, Kyra mira los agentes de tus carriles. Mientras alguno trabaja, eliges esperarlos o detenerlos.
  Después se le pide a cada agente que Kyra reconoce que guarde lo que aprendió, y la instalación empieza cuando lo
  hicieron. El pedido que reciben se puede reescribir en Ajustes.
- La versión nueva se firma con la identidad con la que estaba firmada la Kyra instalada. Una Kyra firmada solo para
  este Mac recibe una identidad propia, guardada en un llavero de Kyra, para que macOS no vuelva a pedir los permisos
  que ya diste.
- Una actualización conserva tus terminales y tus preferencias. Si la versión nueva no abre
  en un minuto, se reponen la anterior y su estado, y Kyra dice una vez que la actualización se deshizo y por qué.
- Una actualización que falla dice qué paso terminó y por qué, y que Kyra quedó como estaba. "Actualizar" empieza de
  nuevo. "Reportar este fallo" abre en tu navegador un issue nuevo del repositorio, ya escrito, para que lo leas y lo
  envíes: Kyra no envía nada por su cuenta, y tu nombre de usuario queda fuera.
- En Linux, y en un Mac con procesador Intel, Kyra sigue avisando de una versión nueva y dice que no puede instalarla
  por sí sola.

### Enlaces en una terminal

- Una dirección web en una terminal se abre en tu navegador con Cmd+clic, o Ctrl+clic en Linux. También un enlace que
  un programa imprime con su propio texto, como los que muestra un agente.

### El servicio de sesiones

- El servicio de sesiones dice su versión, y Kyra te avisa cuando el que está corriendo es de otra versión que la app,
  y puede reiniciarlo. Una versión nueva que reinicia el servicio lo dice antes de que actualices.

### Versiones publicadas

- Cada versión publicada lleva la app, su firma con la llave del proyecto y un `update.json` con la versión y sus
  notas. Una versión que Kyra se negaría a leer no se publica.

## 0.2.9

### Aprobaciones, en el proxy MCP

- Una aprobación lleva ahora la llamada completa, un campo por cada argumento: su nombre, su valor completo, qué tipo
  de valor es, su tamaño y si tiene un secreto oculto. Los largos, de más de 600 caracteres, llegan plegados, y una
  aplicación puede retener "Permitir" hasta que los abras.
- El texto corto de 600 caracteres ya no existe. Un programa que lo mostraba muestra ahora los campos.
- Un secreto se oculta en toda la llamada, por más adentro de un valor que esté.
- Dos nombres de argumento que se ocultan con el mismo texto se muestran ambos, el segundo como `•••• (2)`. Antes se
  perdía uno.
- Una llamada cuyos argumentos ocupan más de 65.536 bytes se rechaza sin preguntar, porque nadie podría verla entera.
  Cada argumento cuenta 96 bytes además de los suyos, así que una llamada con miles de argumentos mínimos también
  se rechaza.
  Las herramientas que solo leen no cambian.

### Emparejamiento, en el proxy MCP

- Un emparejamiento que nadie respondió ya no se guarda como rechazo. El programa no sigue preguntando por su cuenta:
  vuelve a preguntar cuando la aplicación puede hacerlo y se le avisa que busque sus herramientas otra vez. No hace
  falta reconectarlo. A los programas ya emparejados no se les avisa nada. Un rechazo tuyo se mantiene como antes.
- Los programas que todavía esperan tu respuesta se conservan, para que la aplicación pueda mostrarlos como pendientes
  hasta que decidas.
- Un programa que la aplicación puede identificar pregunta una sola vez a la vez, aunque tenga varias conexiones
  abiertas.

## 0.2.8

### Direcciones y variables, en el proxy MCP

- Una clave escrita después del `?` de la dirección de un servidor se guarda ahora con los demás secretos, no en el
  archivo de ajustes, y un error ya no repite la dirección. Las direcciones ya guardadas se convierten la próxima vez
  que arranca el proxy.
- Una conexión que falla sigue diciendo por qué: el estado HTTP, un servidor al que no se pudo llegar o que tardó
  demasiado, demasiadas redirecciones, una respuesta que no es MCP o el rechazo del propio servidor.
- Una dirección con usuario o contraseña se rechaza: usa una cabecera. También las variables `DYLD_INSERT_LIBRARIES`,
  `LD_PRELOAD` y `LD_AUDIT`, que meten otro código dentro de un programa. Un conector ya guardado con alguna de estas
  se conserva, no se usa y se muestra como problema.
- Una lista guardada de las herramientas de un servidor en la que no se puede confiar sigue sin usarse, pero ya no se
  muestra como problema de inmediato: antes se puede volver a preguntar al servidor, y solo se muestra un fallo.
- Los secretos de 8 caracteres o más que un servidor repite en el resultado o el error de una herramienta ahora llegan
  al agente como `••••`, también el token de una cabecera `Bearer` o `Basic`. Uno más corto, o uno que el servidor
  disfrace (codificado, partido), todavía puede pasar. También se detecta sin los espacios que lo rodean, escapado como
  lo escribe JSON y, si es una clave de varias líneas, línea por línea.
- Lo mismo vale para lo que un servidor dice cuando no se pueden listar sus herramientas, cuando se niega a arrancar
  y cuando falla un inicio de sesión: ni el problema que se muestra ni el error repiten esos secretos.
- En las aprobaciones, un valor corto después del `?` de una dirección ya no se oculta por sí solo, para no tapar texto
  común; todo lo que sigue al `?`, completo, se sigue ocultando.
- Un secreto que un servidor repite en la descripción de sus herramientas ahora también llega al agente como `••••`, y
  ya no se escribe en disco con la lista de herramientas. Una herramienta cuyo nombre contiene un secreto se deja fuera
  y se muestra como problema.
- Quitar un conector mientras iniciaba sesión podía dejarle esa sesión al siguiente conector con el mismo nombre.
  Ahora termina con un error y no se guarda nada.
- Un conector traído desde otro lugar ahora puede esperar por ti: nada de él se ejecuta, se conecta ni llega a un agente
  hasta que veas lo que ejecutaría y digas que sí, y el sí no vale si el conector cambió mientras tanto.
- Un conector agregado al proxy empieza siempre como de solo lectura, venga como venga.
- Una herramienta deja de ejecutarse sin preguntar cuando su servidor cambia su descripción, lo que recibe o cómo se
  describe a sí misma, y la pregunta puede mostrar cómo era y cómo es ahora.
- Lo que un servidor llama de solo lectura ahora es solo una sugerencia: un conector recién agregado no ejecuta nada
  por su cuenta hasta que aceptes sus herramientas, una por una o varias a la vez. Lo que ya se ejecutaba sin preguntar
  sigue haciéndolo, hasta que cambie.
- Una versión anterior del proxy no lee los ajustes una vez que registran lo que aceptaste: los aparta y arranca sin
  conectores.
- Un servidor que avisa que sus herramientas cambiaron se vuelve a consultar, como máximo una vez por minuto, y
  también el que una llamada pone en marcha. Un servidor detenido no se inicia para eso.
  Si la consulta falla, las herramientas aceptadas preguntan hasta que una funcione.
- Cada fallo que el proxy cuenta trae ahora además una clase, así un programa que lo use puede decirlo con sus propias
  palabras sin leer el texto.
- Un programa puede traer un conector que ya tenías con el proxy ya en marcha, y se trata como uno encontrado al
  arrancar: lo que su servidor declara de solo lectura se vuelve a ofrecer, y pregunta antes de ejecutarse.
- Un programa que use el proxy puede retener un momento el arranque de los servidores locales, para que ninguno se quede
  con una conexión que ese programa todavía está preparando.
- Un servidor que rechaza una clave o un inicio de sesión ahora se informa como credenciales rechazadas, no como un
  servidor inalcanzable o detenido. Un almacén de secretos que falla durante un inicio de sesión se informa como tal.
- Un conector de antes que todavía esperaba tu aprobación sigue esperando.
- La documentación del proxy ahora dice qué escribe en los registros una de sus bibliotecas, que puede incluir secretos,
  y que el programa que use el proxy debe descartar esos registros.
- Kyra todavía no usa el proxy, así que nada cambia en lo que ves.

## 0.2.7

### La última letra de un renglón, entera

- En la terminal, la última letra de un renglón completo ya no pierde su lado derecho.

## 0.2.6

### Una barra de desplazamiento que no estorba en la terminal

- La barra de desplazamiento de la terminal ya no tapa las últimas letras de un renglón completo, y desapareció la
  franja blanca que se veía en el borde derecho en un Mac configurado para mostrar siempre las barras. Ahora es fina,
  usa los colores de la terminal y sigue viéndose a través de una ventana translúcida.
- El texto seleccionado en la terminal se muestra en el violeta de Kyra.

### Ajustes que pueden crecer, para el proxy MCP

- El proxy MCP guarda sus ajustes en un formato nuevo al que las versiones futuras pueden agregar datos, firmado sobre
  exactamente lo que se guarda. Un archivo de ajustes anterior se convierte la primera vez que se guarda un cambio.
  Kyra todavía no usa el proxy, así que nada cambia en lo que ves.

## 0.2.5

### Un proxy MCP más seguro

- El proxy MCP, la pieza interna que permitirá a tus agentes llegar a tus conectores MCP, es más difícil de engañar:
  una llamada que apruebas después de que el programa la abandonó ya no se ejecuta, el inicio de sesión solo abre
  direcciones web, y las listas de herramientas que guarda en disco van firmadas, así que una lista modificada a tus
  espaldas no se usa. Kyra todavía no usa el proxy, así que no cambia nada de lo que ves.

## 0.2.4

### Base para conectar tus herramientas

- Una pieza interna nueva, el proxy MCP, prepara a Kyra para ofrecer a tus agentes un solo lugar para llegar a tus
  conectores MCP (programas locales y servicios remotos, con inicio de sesión), con tu aprobación en cada llamada que no
  sea de solo lectura. Kyra todavía no lo usa, así que no cambia nada de lo que ves.

## 0.2.3

### Otros programas pueden abrir un carril

- `kyra-sessiond open` abre un carril en una carpeta, con un nombre y un comando, para otro programa tuyo (ver
  `docs/lane-entry.md`). Aparece en la lista de carriles con ese nombre.
- Los diálogos se ven sólidos con cualquier opacidad de la ventana: la terminal de atrás ya no se trasluce en su texto.
- La lista de archivos del panel de documentos y código se ve sólida con cualquier opacidad de la ventana.

## 0.2.2

### Toda la interfaz en tu idioma

- Todo lo que muestra Kyra está ahora en inglés o en español: los carriles, las terminales, la revisión del código,
  los documentos, la evidencia de las pruebas, los diálogos, los avisos y el menú nativo.
- Las tarjetas de un issue (una SOL) usan cuatro colores en vez de dos, para distinguir hasta cuatro repositorios.
- Un estado de un agente que Kyra aún no conoce se muestra tal como llega, en lugar de romper la lista de carriles.

## 0.2.1

### Inglés y español

- Elige el idioma en Ajustes: inglés, español o el del sistema.
- Los Ajustes, esta lista de cambios y el registro de cambios están en los dos idiomas.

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
