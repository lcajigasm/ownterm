# OwnTerm · protocolo de rendimiento v1

El objetivo es comparar dos binarios locales del mismo equipo. No hay cifras de rendimiento publicadas todavía. Las pruebas sintéticas verifican el colector y los cálculos. Falta calibrar y probar el controlador gráfico en hardware Linux/X11 con AMDGPU. El protocolo admite otros controladores Python mediante `--driver`, pero exige mantener el mismo controlador y configuración entre base y candidato.

## Preparación

1. Usa una estación de pruebas aislada, sin sesiones personales, credenciales ni otras ventanas. El controlador activa una ventana por PID y envía teclas a través de X11. Necesita un gestor de ventanas, `xdotool`, Python 3 con Pillow y acceso de lectura al contador AMDGPU `gpu_busy_percent`. No lo ejecutes sobre un escritorio en uso. Establece `XAUTHORITY` explícitamente antes de lanzar el colector si tu servidor X11 lo necesita.
2. Compila ambos binarios con el mismo perfil de release, toolchain y opciones. Copia cada ejecutable a una ruta estable. Espera al fin de las compilaciones. Usa corriente alterna, igual modo de energía, el mismo monitor, escalado, frecuencia y compositor. Deja estabilizar temperaturas y suspende otras cargas. Descarta y reinicia la serie completa si cambian las condiciones.
3. Copia [la plantilla](benchmark-setup.example.json) a `setup.json` fuera del repositorio. Usa un identificador local estable para el equipo. Anota CPU, memoria, GPU, controlador, energía, compilador, perfil, versiones de Pillow, Python, xdotool, compositor y condiciones de captura. Obtén `os` con `python3 -c 'import platform; print(platform.platform())'`. Usa `xdotool getdisplaygeometry` para la resolución. En `shell` escribe la ruta absoluta seguida de la versión, por ejemplo `/bin/bash 5.2.21`. Verifica manualmente la shell y fuente que OwnTerm aplica al perfil vacío. Incluye la familia, tamaño y escala. Solo el sistema, la resolución y los datos de ejecución se comprueban automáticamente.
4. Genera el corpus con `python3 scripts/ownterm_benchmark.py corpus > /tmp/ownterm-bulk.txt`. Debe tener 100.001 líneas y SHA-256 `c92eaff354eb0232046f7c55d84416ea1adedd46808bc2ecedf5fd38c67a45fd`. Conserva al menos las últimas 1.000 líneas del buffer.
5. Con un perfil desechable ensaya la secuencia siguiente. Ajusta los atajos de la plantilla al teclado y a la versión probada. Cada entrada de `splits` contiene una secuencia de teclas xdotool que crea un único panel. Incluye navegación si es necesario para evitar paneles demasiado pequeños. Confirma los diez paneles antes de guardar el último patrón.

## Calibración visual

Fija geometría y posición de ventana mediante el gestor. Para cada estado elige un rectángulo estable, sin cursor, reloj, rutas o texto aleatorio. Ejecuta desde otra consola del mismo servidor X11 `python3 scripts/ownterm_x11.py frame 20 100 120 125`. Sustituye las coordenadas de ejemplo por izquierda, arriba, derecha y abajo en píxeles absolutos. Guarda el rectángulo y el hash RGB impreso en `layout.targets`. Comprueba que cada patrón solo aparece al completar su transición. El controlador aborta ante ausencia de evidencia, pérdida del foco antes de enviar teclas o una transición que ya figuraba en pantalla.

| Patrón | Estado observable |
| --- | --- |
| prompt | Primer prompt interactivo con la shell lista para escribir |
| key | Caracter x visible en la entrada |
| bulk | Tras borrar x, escribir `cat /tmp/ownterm-bulk.txt` y pulsar Intro, aparece OWNTERM_BULK_DONE |
| scroll | Tras una página hacia atrás, aparece una línea elegida del corpus |
| find | Cuadro de búsqueda abierto |
| prefix | Al escribir OWNTERM_NEEDL hay dos coincidencias |
| search | Al añadir la E final queda una coincidencia |
| ten | Tras Escape y nueve divisiones, los separadores confirman el diseño completo de diez paneles |

Repite la calibración si cambia la geometría, el tema o la representación. Con una calibración distinta genera otra base. Los binarios con cambios visuales intencionados pueden necesitar regiones independientes del texto modificado.

## Recogida y comparación

```sh
python3 -B scripts/test_ownterm_benchmark.py
python3 scripts/ownterm_benchmark.py collect --binary /opt/bench/base/ownterm \
  --driver scripts/ownterm_x11.py --setup setup.json --version base-REV --output base.json
python3 scripts/ownterm_benchmark.py collect --binary /opt/bench/new/ownterm \
  --driver scripts/ownterm_x11.py --setup setup.json --version new-REV --output new.json
python3 scripts/ownterm_benchmark.py report new.json --baseline base.json > comparison.md
```

Sustituye `REV` por la revisión o versión exacta. Cada archivo incluye 30 observaciones en frío y 30 en caliente, configuración y hashes del ejecutable, controlador y corpus. El orden alterna por parejas. Frío significa proceso y perfil nuevos. Caliente usa el mismo perfil tras iniciar, esperar al prompt, mantener dos segundos y terminar el proceso de preparación. El sistema operativo conserva sus cachés en ambos casos. Cada pasada usa un HOME privado. El colector rechaza sobrescribir un resultado o mezclar hardware, perfiles, controlador o corpus distintos.

- Los tiempos en milisegundos miden desde el lanzamiento o la inyección de tecla hasta detectar el patrón visual. Incluyen el coste de xdotool y la captura. Son aproximaciones de software. Para medir fotones físicos o latencia subfotograma se requiere instrumentación externa.
- La salida masiva empieza al enviar Intro. El scroll mide una página. La búsqueda mide el tiempo desde la última tecla hasta el recuento final.
- Tras tres segundos de reposo se toman 50 muestras a intervalos de 100 ms. RSS es la mediana del proceso principal en MiB. CPU es su consumo de tiempo de proceso sobre tiempo real, con 100 % por núcleo. GPU es la media de ocupación del dispositivo completo. Se repite con diez paneles después de la carga. No incluye memoria ni CPU de procesos hijos. No mide potencia eléctrica.
- La mediana usa las posiciones 15 y 16. El p95 usa rango más próximo superior, posición 29 de 30. No se eliminan atípicos. Cada métrica se compara por separado y siempre se prefiere el valor inferior. Un aumento superior al 10 % en mediana o p95 exige revisión y devuelve código 2. Un valor positivo tras una base cero también exige revisión. La comparación usa valores sin redondear.

Conserva y publica ambos JSON, el Markdown y la explicación de cualquier regresión. Antes de atribuirla al código repite invirtiendo el orden de los binarios y revisa la carga ajena y las condiciones térmicas. No extrapoles resultados entre máquinas o a otros sistemas.
