# Berners

Navegador mínimo para Windows, hecho en Rust, en honor a Tim Berners-Lee.
Está pensado para gastar la menor memoria RAM posible.

## Uso

Abre `dist\Berners\berners.exe`. Necesita los dos archivos de esa carpeta, que puedes mover a donde quieras.

| Acción | Cómo |
|---|---|
| Buscar o ir a una web | Escribe en la barra de arriba o en el buscador de inicio y pulsa Enter |
| Ir a la barra de direcciones | `Ctrl + L` |
| Ver todas las pestañas | Botón de los 4 cuadritos (arriba a la derecha) o `Ctrl + Tab`. Dentro, elige con las flechas, entra con `Enter` y cierra la elegida con `Retroceso` (⌫) o `Supr` |
| Cambiar de pestaña como con Alt + Tab | Pulsa `Alt` y mantenlo: salen las pestañas al momento. Sin soltarlo, elige con las flechas; al soltar `Alt` entras en la elegida |
| Nueva pestaña / cerrar pestaña | `Ctrl + T` / `Ctrl + W` |
| Reabrir la pestaña cerrada | `Ctrl + Mayús + T` (recuerda las últimas 25) |
| Ir a una pestaña | `Alt + 1` … `Alt + 8`; `Alt + 9` va a la última |
| Pestaña siguiente / anterior | `Ctrl + AvPág` / `Ctrl + RePág` |
| Detener la carga | `Esc` |
| Buscar en la página | `Ctrl + F` |
| Atrás / Adelante | Botones de la barra o los botones laterales del ratón |
| Recargar | Botón o `F5` |
| Zoom | `Ctrl + rueda del ratón` o `Ctrl + +` / `Ctrl + -` |
| Recuperar las pestañas | Automático: al abrir Berners vuelven las de la última vez (aunque se haya cerrado de golpe). Se guardan en `%LOCALAPPDATA%\Berners\sesion.txt` |
| Modo oscuro / claro | Botón de la luna (o el sol) arriba a la derecha. Sin tocarlo, Berners sigue el tema de Windows |
| Ventana privada | `Ctrl + Mayús + N`, o el botón **Ventana privada** en la vista de pestañas. Al cerrarla no queda historial, cookies ni pestañas |
| Permisos de las webs | Cuando una web pide cámara, micrófono, ubicación o notificaciones, Berners pregunta bajo la barra y recuerda tu respuesta. Se cambian en **Ajustes** |
| Sitios protegidos | Bancos, correo y redes funcionan en su propio proceso, separados del resto. Al escribir una contraseña en un sitio nuevo, Berners lo protege solo. Se ven en **Ajustes** |
| Borrar datos de navegación | **Ajustes**: historial, caché, cookies (cierra sesiones) y permisos |
| Activar la GPU | Abre `berners.exe --gpu` |
| Configurar el buscador | Enlace **Ajustes** en la portada o en los resultados |

## Consumo medido (memoria privada, todos los procesos)

| Página | Berners |
|---|---|
| Inicio de Berners | ~94 MB |
| es.wikipedia.org | ~133 MB |
| youtube.com | ~359 MB |

## Cómo ahorra memoria

- Usa WebView2, el motor que ya trae Windows. No carga un navegador completo aparte.
- Pestañas dormidas: las que no miras liberan memoria al momento, y tras 15 minutos sin usarse se descartan (queda su miniatura y se recargan al volver). Las que suenan (música, vídeos) no se descartan.
- Usa un único proceso para dibujar todas las webs y no tiene servicios en segundo plano: ni sincronización, ni traductor, ni telemetría. La barra y las páginas de Berners van en otro aparte, para que una web pesada cargando nunca deje la barra sin responder.
- No usa la GPU por defecto, lo que ahorra unos 100 MB. A cambio, el procesador trabaja algo más al desplazarte o ver vídeos.
- Bloquea anuncios y rastreadores, y activa la prevención de rastreo estricta.
- Al minimizarlo, libera toda la memoria que puede.

## Lo que hay que saber

- **El buscador**: la portada, la página de resultados y la barra son de Berners. Los resultados vienen de la API de Brave Search con tu propia clave y se muestran con el diseño de Berners. Si no hay clave, se acaba el cupo o no hay conexión con la API, Berners usa DuckDuckGo (versión ligera) automáticamente.
- **El aislamiento de sitios está desactivado** para ahorrar memoria. Es una protección extra contra webs maliciosas. No metas contraseñas importantes en webs de poca confianza.
- Las descargas usan la ventana de descargas propia de WebView2.

## Compilar

```powershell
powershell -ExecutionPolicy Bypass -File .\compilar.ps1
```

Requiere Rust con la cadena `x86_64-pc-windows-gnu` y MinGW (WinLibs) para `dlltool`.
