//! El buscador Berners: portada, pagina de resultados propia y ajustes.
//!
//! Los resultados se piden a la API de Brave Search con la clave del usuario
//! y se muestran con el diseno de Berners. Sin clave, sin cupo o sin conexion,
//! se usa DuckDuckGo (version ligera) como respaldo.

use std::{
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use serde_json::Value;
use wry::{
    RequestAsyncResponder,
    http::{Request, Response, header},
};

use super::{HTML_BARRA, HTML_INICIO, INICIO, LOGO, codificar, decodificar, direccion, privacidad, texto_js};

type Borrador = Box<dyn Fn(bool, bool) + Send>;
static BORRAR_DATOS: OnceLock<Mutex<Borrador>> = OnceLock::new();

/// Berners dice aqui como borrar cookies y cache (eso solo lo puede hacer el motor).
pub fn al_borrar_datos(f: impl Fn(bool, bool) + Send + 'static) {
    let _ = BORRAR_DATOS.set(Mutex::new(Box::new(f)));
}

const API: &str = "https://api.search.brave.com/res/v1/web/search";
const DUCKDUCKGO: &str = "https://html.duckduckgo.com/html/?q=";
const POR_PAGINA: u32 = 10;
// Servicio publico de sugerencias de DuckDuckGo (el mismo que usan los navegadores).
const SUGERENCIAS: &str = "https://duckduckgo.com/ac/";
const MAX_HISTORIAL: usize = 200;
const JS_SUGERENCIAS: &str = include_str!("../assets/sugerencias.js");

/// Atiende todas las peticiones a http://berners.localhost/
pub fn servir(req: Request<Vec<u8>>, r: RequestAsyncResponder) {
    match req.uri().path() {
        "/" | "/index.html" => r.respond(html(HTML_INICIO.to_string())),
        "/barra" => r.respond(html(HTML_BARRA.to_string())),
        "/logo.png" => r.respond(
            Response::builder()
                .header(header::CONTENT_TYPE, "image/png")
                .header(header::CACHE_CONTROL, "max-age=31536000")
                .body(LOGO)
                .unwrap(),
        ),
        "/sugerencias.js" => r.respond(
            Response::builder()
                .header(header::CONTENT_TYPE, "text/javascript; charset=utf-8")
                .body(JS_SUGERENCIAS.as_bytes())
                .unwrap(),
        ),
        "/frecuentes" => {
            // En la ventana privada no se ensena lo que visitas normalmente.
            if !peticion_propia(&req) || privacidad::privada() {
                return r.respond(json("[]".into()));
            }
            let quitar = parametro(req.uri().query().unwrap_or(""), "quitar");
            if !quitar.is_empty() {
                quitar_frecuente(&quitar);
            }
            r.respond(json(frecuentes()));
        }
        "/sugerir" => {
            if !peticion_propia(&req) {
                return r.respond(json(r#"{"historial":[],"web":[]}"#.into()));
            }
            let consulta = req.uri().query().unwrap_or("");
            let quitar = parametro(consulta, "quitar");
            let quitar_sitio = parametro(consulta, "quitar_sitio");
            if !quitar.is_empty() || !quitar_sitio.is_empty() {
                if !quitar.is_empty() {
                    quitar_historial(&quitar);
                }
                if !quitar_sitio.is_empty() {
                    quitar_visita(&quitar_sitio);
                }
                return r.respond(json(r#"{"historial":[],"web":[]}"#.into()));
            }
            let q = parametro(consulta, "q");
            let con_web = parametro(consulta, "web") != "0";
            let con_local = parametro(consulta, "local") != "0";
            if con_web {
                std::thread::spawn(move || r.respond(json(sugerir(&q, true, con_local))));
            } else {
                r.respond(json(sugerir(&q, false, con_local)));
            }
        }
        "/buscar" => {
            if !peticion_propia(&req) {
                return r.respond(html(redirigir(INICIO)));
            }
            let consulta = parametro(req.uri().query().unwrap_or(""), "q");
            let q = consulta.trim().to_string();
            let pagina = parametro(req.uri().query().unwrap_or(""), "p")
                .parse::<u32>()
                .unwrap_or(0)
                .min(9);
            if q.is_empty() {
                return r.respond(html(redirigir(INICIO)));
            }
            if let Some(url) = direccion(&q) {
                return r.respond(html(redirigir(&url)));
            }
            if pagina == 0 {
                agregar_historial(&q);
            }
            // La busqueda va en otro hilo: la ventana nunca se congela.
            std::thread::spawn(move || r.respond(html(buscar(&q, pagina))));
        }
        "/ajustes" => {
            if req.method() == "POST" {
                let origen = req.headers().get(header::ORIGIN).and_then(|o| o.to_str().ok());
                if origen != Some(INICIO.trim_end_matches('/')) {
                    return r.respond(html(redirigir(INICIO)));
                }
                let cuerpo = String::from_utf8_lossy(req.body()).into_owned();
                let accion = parametro(&cuerpo, "accion");
                let marcado = |n: &str| !parametro(&cuerpo, n).is_empty();
                let aviso = if accion == "borrar_datos" {
                    if marcado("historial") {
                        let _ = std::fs::remove_file(archivo_historial());
                        let _ = std::fs::remove_file(archivo_sitios());
                        borrar_cache();
                    }
                    if marcado("permisos") {
                        privacidad::borrar_permisos();
                    }
                    let (sitios, cache) = (marcado("sitios"), marcado("cache"));
                    if sitios || cache {
                        if let Some(f) = BORRAR_DATOS.get().and_then(|m| m.lock().ok()) {
                            f(sitios, cache);
                        }
                    }
                    if !(marcado("historial") || marcado("permisos") || sitios || cache) {
                        "Marca primero lo que quieres borrar."
                    } else if sitios {
                        "Datos borrados. Las webs que tengas abiertas te pedirán iniciar sesión al recargarlas."
                    } else {
                        "Datos borrados."
                    }
                } else if accion == "agregar_protegido" {
                    match privacidad::limpiar_sitio(&parametro(&cuerpo, "sitio")) {
                        Some(d) => {
                            privacidad::agregar(&d);
                            "Sitio protegido. Se aplica la próxima vez que abras Berners."
                        }
                        None => "Escribe un sitio válido, por ejemplo mibanco.com",
                    }
                } else if accion == "quitar_protegido" {
                    privacidad::quitar(&parametro(&cuerpo, "sitio"));
                    "Sitio quitado. Se aplica la próxima vez que abras Berners."
                } else if accion == "quitar_permiso" {
                    privacidad::quitar_permiso(&parametro(&cuerpo, "origen"), &parametro(&cuerpo, "tipo"));
                    "Permiso quitado. La próxima vez que lo pida, Berners te preguntará."
                } else if accion == "borrar" {
                    let _ = std::fs::remove_file(archivo_clave());
                    "Clave borrada. Berners usará DuckDuckGo."
                } else {
                    let clave = parametro(&cuerpo, "clave").trim().to_string();
                    if clave.is_empty() {
                        "Pega tu clave antes de guardar."
                    } else if guardar_clave(&clave).is_ok() {
                        "Clave guardada. Ya puedes buscar con Berners."
                    } else {
                        "No se pudo guardar la clave."
                    }
                };
                r.respond(html(pagina_ajustes(aviso)));
            } else {
                r.respond(html(pagina_ajustes("")));
            }
        }
        _ => r.respond(
            Response::builder()
                .status(404)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .body(b"No encontrado".to_vec())
                .unwrap(),
        ),
    }
}

// ---------------------------------------------------------------------------
// Busqueda

struct Resultado {
    titulo: String,
    url: String,
    sitio: String,
    descripcion: String,
    fecha: String,
}

enum Respuesta {
    Resultados(Vec<Resultado>, bool),
    ClaveInvalida,
    SinCupo,
}

fn buscar(q: &str, pagina: u32) -> String {
    let Some(clave) = leer_clave() else {
        return redirigir(&url_duckduckgo(q));
    };
    let respuesta = match cache_leer(q, pagina) {
        Some(cuerpo) => interpretar(&cuerpo),
        None => consultar(&clave, q, pagina),
    };
    match respuesta {
        Ok(Respuesta::Resultados(lista, hay_mas)) => pagina_resultados(q, pagina, &lista, hay_mas),
        Ok(Respuesta::ClaveInvalida) => pagina_aviso(
            q,
            "Tu clave de Brave Search no es válida o ha caducado.",
            true,
        ),
        // Sin cupo este mes o sin conexion con la API: respaldo automatico.
        Ok(Respuesta::SinCupo) | Err(_) => redirigir(&url_duckduckgo(q)),
    }
}

fn agente() -> &'static ureq::Agent {
    static AGENTE: OnceLock<ureq::Agent> = OnceLock::new();
    AGENTE.get_or_init(|| {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .build();
        ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(Duration::from_secs(8)))
            .http_status_as_error(false)
            .user_agent("Berners/0.1")
            .build()
            .into()
    })
}

fn consultar(clave: &str, q: &str, pagina: u32) -> Result<Respuesta, Box<dyn std::error::Error>> {
    let mut resp = agente()
        .get(API)
        .query("q", q)
        .query("count", POR_PAGINA.to_string())
        .query("offset", pagina.to_string())
        .query("search_lang", "es")
        .query("ui_lang", "es-ES")
        .header("Accept", "application/json")
        .header("X-Subscription-Token", clave)
        .call()?;

    let estado = resp.status().as_u16();
    let cuerpo = resp.body_mut().read_to_string()?;
    if estado != 200 {
        // Ejemplo: {"error":{"code":"SUBSCRIPTION_TOKEN_INVALID",...},"status":422}
        let codigo = serde_json::from_str::<Value>(&cuerpo)
            .ok()
            .and_then(|j| j["error"]["code"].as_str().map(str::to_string))
            .unwrap_or_default();
        return if estado == 401 || estado == 403 || codigo.contains("TOKEN") {
            Ok(Respuesta::ClaveInvalida)
        } else if estado == 402 || estado == 429 || codigo.contains("QUOTA") || codigo.contains("RATE") {
            Ok(Respuesta::SinCupo)
        } else {
            Err(format!("estado {estado} {codigo}").into())
        };
    }

    let respuesta = interpretar(&cuerpo)?;
    cache_guardar(q, pagina, &cuerpo);
    Ok(respuesta)
}

// --- Cache de resultados ---
// Recargar una pestaña de resultados o restaurarla al abrir Berners no vuelve
// a pedir la busqueda a Brave: cada consulta cuenta en el cupo mensual.

const CACHE_HORAS: u64 = 24;
const CACHE_MAXIMO: usize = 40;

fn carpeta_cache() -> PathBuf {
    archivo_clave().with_file_name("resultados")
}

fn clave_cache(q: &str, pagina: u32) -> String {
    format!("{}\t{pagina}", q.trim().to_lowercase())
}

fn archivo_cache(clave: &str) -> PathBuf {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in clave.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    carpeta_cache().join(format!("{h:016x}.json"))
}

fn memoria_cache() -> &'static Mutex<Vec<(String, std::time::Instant, String)>> {
    static M: OnceLock<Mutex<Vec<(String, std::time::Instant, String)>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Vec::new()))
}

fn cache_leer(q: &str, pagina: u32) -> Option<String> {
    let clave = clave_cache(q, pagina);
    let vida = Duration::from_secs(CACHE_HORAS * 3600);
    if let Some((_, cuando, cuerpo)) = memoria_cache().lock().ok()?.iter().find(|(c, _, _)| *c == clave) {
        if cuando.elapsed() < vida {
            return Some(cuerpo.clone());
        }
    }
    if privacidad::privada() {
        return None;
    }
    let ruta = archivo_cache(&clave);
    let edad = std::fs::metadata(&ruta).ok()?.modified().ok()?.elapsed().ok()?;
    if edad > vida {
        let _ = std::fs::remove_file(&ruta);
        return None;
    }
    let texto = std::fs::read_to_string(&ruta).ok()?;
    let (cabecera, cuerpo) = texto.split_once('\n')?;
    (cabecera == clave).then(|| cuerpo.to_string())
}

fn cache_guardar(q: &str, pagina: u32, cuerpo: &str) {
    let clave = clave_cache(q, pagina);
    if let Ok(mut m) = memoria_cache().lock() {
        m.retain(|(c, _, _)| *c != clave);
        m.push((clave.clone(), std::time::Instant::now(), cuerpo.to_string()));
        if m.len() > CACHE_MAXIMO {
            m.remove(0);
        }
    }
    if privacidad::privada() {
        return;
    }
    let carpeta = carpeta_cache();
    if std::fs::create_dir_all(&carpeta).is_err() {
        return;
    }
    let _ = std::fs::write(archivo_cache(&clave), format!("{clave}\n{cuerpo}"));
    // Se quedan solo las mas recientes.
    let Ok(lectura) = std::fs::read_dir(&carpeta) else { return };
    let mut archivos: Vec<_> = lectura
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if archivos.len() > CACHE_MAXIMO {
        archivos.sort();
        for (_, ruta) in &archivos[..archivos.len() - CACHE_MAXIMO] {
            let _ = std::fs::remove_file(ruta);
        }
    }
}

fn borrar_cache() {
    if let Ok(mut m) = memoria_cache().lock() {
        m.clear();
    }
    let _ = std::fs::remove_dir_all(carpeta_cache());
}

/// Convierte la respuesta JSON de la API en resultados.
fn interpretar(cuerpo: &str) -> Result<Respuesta, Box<dyn std::error::Error>> {
    let json: Value = serde_json::from_str(cuerpo)?;
    let texto = |v: &Value| v.as_str().unwrap_or("").to_string();

    let lista = json["web"]["results"]
        .as_array()
        .map(|v| v.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter_map(|r| {
            let url = texto(&r["url"]);
            // Solo enlaces web normales (nunca "javascript:" ni similares).
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return None;
            }
            let mut sitio = texto(&r["profile"]["name"]);
            if sitio.is_empty() {
                sitio = texto(&r["meta_url"]["hostname"]);
            }
            Some(Resultado {
                titulo: texto(&r["title"]),
                url,
                sitio,
                descripcion: texto(&r["description"]),
                fecha: texto(&r["age"]),
            })
        })
        .collect();
    let hay_mas = json["query"]["more_results_available"].as_bool().unwrap_or(false);
    Ok(Respuesta::Resultados(lista, hay_mas))
}

fn url_duckduckgo(q: &str) -> String {
    format!("{DUCKDUCKGO}{}", codificar(q))
}

// ---------------------------------------------------------------------------
// Paginas

const ESTILO: &str = r#"
:root { color-scheme: light dark; }
* { box-sizing: border-box; margin: 0; }
html, body { background: #fff; color: #111; font: 15px/1.5 system-ui, "Segoe UI", sans-serif; }
header { display: flex; align-items: center; gap: 24px; padding: 18px 28px; border-bottom: 1px solid #ececec; }
header img { width: 128px; height: auto; display: block; }
header form { flex: 1; max-width: 620px; }
header form { position: relative; }
header .lupa { position: absolute; left: 17px; top: 13px; width: 16px; height: 16px; fill: none; stroke: #8a8a8a; stroke-width: 1.75; stroke-linecap: round; stroke-linejoin: round; pointer-events: none; z-index: 1; }
header input { width: 100%; height: 42px; padding: 0 20px 0 44px; background: #fff; color: #111; border: 1px solid #cfcfcf; border-radius: 21px; font: inherit; outline: none; }
header input:focus { border-color: #111; }
header .aj { color: #777; font-size: 13px; text-decoration: none; margin-left: auto; }
main { max-width: 680px; margin: 0 0 0 180px; padding: 22px 28px 8px; }
.r { margin-bottom: 26px; }
.r .s { color: #555; font-size: 13px; overflow-wrap: anywhere; }
.r a { color: #1a0dab; font-size: 19px; text-decoration: none; line-height: 1.3; }
.r a:hover { text-decoration: underline; }
.r a:visited { color: #681da8; }
.r p { color: #333; margin-top: 3px; }
.r .f { color: #888; }
.r .n { margin-right: 8px; color: #333; }
nav { display: flex; gap: 12px; max-width: 680px; margin: 0 0 40px 180px; padding: 0 28px; }
nav a { padding: 8px 18px; border: 1px solid #ddd; border-radius: 18px; color: #111; text-decoration: none; }
nav a:hover { border-color: #111; }
.aviso { padding: 18px 20px; border: 1px solid #e3e3e3; border-radius: 12px; background: #fafafa; }
.aviso a { color: #1a0dab; }
footer { color: #aaa; font-size: 12px; text-align: center; padding: 20px; }
@media (max-width: 900px) { main, nav { margin-left: 0; } }
@media (prefers-color-scheme: dark) {
  html, body { background: #1b1b1d; color: #e8e8e6; }
  header { border-bottom-color: #313134; }
  header img { filter: invert(1); mix-blend-mode: screen; }
  header input { background: #2c2c2f; border-color: #46464a; color: #ececea; }
  header input:focus { border-color: #d8d8d6; }
  header .lupa { stroke: #a0a0a0; }
  header .aj { color: #a0a0a0; }
  .r .s, .r .n { color: #b8b8b6; }
  .r a { color: #8ab4f8; }
  .r a:visited { color: #c58af9; }
  .r p { color: #d0d0ce; }
  .r .f { color: #8e8e8e; }
  nav a { border-color: #46464a; color: #e8e8e6; }
  nav a:hover { border-color: #d8d8d6; }
  .aviso { background: #232325; border-color: #3a3a3d; }
  .aviso a, main a { color: #8ab4f8; }
  footer { color: #77777a; }
}
"#;

fn cabecera(q: &str) -> String {
    format!(
        r#"<header><a href="/"><img src="/logo.png" alt="BERNERS"></a>
<form action="/buscar" autocomplete="off" data-sugerir><svg class="lupa" viewBox="0 0 24 24" aria-hidden="true"><circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/></svg><input name="q" value="{}" spellcheck="false" placeholder="Buscar en la web"></form>
<a class="aj" href="/ajustes">Ajustes</a></header><script src="/sugerencias.js" defer></script>"#,
        esc(q)
    )
}

fn pagina_resultados(q: &str, pagina: u32, lista: &[Resultado], hay_mas: bool) -> String {
    let mut cuerpo = String::new();
    if lista.is_empty() {
        cuerpo.push_str(&format!(
            r#"<div class="aviso">No se encontraron resultados para <b>{}</b>.</div>"#,
            esc(q)
        ));
    }
    for r in lista {
        let fecha = if r.fecha.is_empty() {
            String::new()
        } else {
            format!(r#"<span class="f">{}.</span> "#, esc(&limpiar(&r.fecha)))
        };
        cuerpo.push_str(&format!(
            r#"<div class="r"><div class="s">{sitio}{url}</div><a href="{href}">{titulo}</a><p>{fecha}{desc}</p></div>"#,
            sitio = if r.sitio.is_empty() { String::new() } else { format!(r#"<span class="n">{}</span>"#, esc(&limpiar(&r.sitio))) },
            url = esc(&r.url),
            href = esc(&r.url),
            titulo = con_negritas(&sin_rayas(&r.titulo)),
            fecha = fecha,
            desc = con_negritas(&sin_rayas(&r.descripcion)),
        ));
    }

    let enlace = |p: u32| format!("/buscar?q={}&p={p}", codificar(q));
    let mut nav = String::new();
    if pagina > 0 {
        nav.push_str(&format!(r#"<a href="{}">Anterior</a>"#, enlace(pagina - 1)));
    }
    if hay_mas && pagina < 9 {
        nav.push_str(&format!(r#"<a href="{}">Siguiente</a>"#, enlace(pagina + 1)));
    }

    format!(
        r#"<!DOCTYPE html><html lang="es"><head><meta charset="utf-8"><title>{titulo}</title><style>{ESTILO}</style></head>
<body>{cab}<main>{cuerpo}</main><nav>{nav}</nav><footer>Resultados web de Brave Search</footer></body></html>"#,
        titulo = esc(q),
        cab = cabecera(q),
    )
}

fn pagina_aviso(q: &str, mensaje: &str, ir_a_ajustes: bool) -> String {
    let ajustes = if ir_a_ajustes { r#" <a href="/ajustes">Revisa tu clave en Ajustes</a>."# } else { "" };
    format!(
        r#"<!DOCTYPE html><html lang="es"><head><meta charset="utf-8"><title>{titulo}</title><style>{ESTILO}</style></head>
<body>{cab}<main><div class="aviso">{msg}{ajustes}<br><br><a href="{ddg}">Ver los resultados de "{titulo}" en DuckDuckGo</a></div></main></body></html>"#,
        titulo = esc(q),
        cab = cabecera(q),
        msg = esc(mensaje),
        ddg = esc(&url_duckduckgo(q)),
    )
}

fn pagina_ajustes(aviso: &str) -> String {
    let estado = match leer_clave() {
        Some(c) => format!(
            "Clave configurada: <b>{}...{}</b>. Las búsquedas usan los resultados de Berners.",
            esc(&c.chars().take(4).collect::<String>()),
            esc(&c.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<String>()),
        ),
        None => "No hay clave configurada. Ahora mismo las búsquedas usan DuckDuckGo.".to_string(),
    };
    let aviso = if aviso.is_empty() {
        String::new()
    } else {
        format!(r#"<div class="aviso" style="margin-bottom:22px"><b>{}</b></div>"#, esc(aviso))
    };
    format!(
        r#"<!DOCTYPE html><html lang="es"><head><meta charset="utf-8"><title>Ajustes</title><style>{ESTILO}
.aj-form {{ display: flex; gap: 10px; margin: 18px 0 10px; }}
.aj-form input {{ flex: 1; height: 42px; padding: 0 16px; border: 1px solid #cfcfcf; border-radius: 10px; font: inherit; outline: none; }}
.aj-form input:focus {{ border-color: #111; }}
button {{ height: 42px; padding: 0 20px; border: 0; border-radius: 10px; background: #111; color: #fff; font: inherit; cursor: pointer; }}
button.sec {{ background: #eee; color: #111; }}
h1 {{ font-size: 24px; margin-bottom: 14px; }} h2 {{ font-size: 17px; margin: 26px 0 8px; }}
ol {{ padding-left: 22px; color: #333; }} li {{ margin: 4px 0; }} .nota {{ color: #777; font-size: 13px; }}
.filas {{ border: 1px solid #e3e3e3; border-radius: 10px; margin: 12px 0; }}
.fila {{ display: flex; align-items: center; gap: 12px; padding: 8px 8px 8px 16px; border-top: 1px solid #ececec; }}
.fila:first-child {{ border-top: 0; }}
.fila span {{ flex: 1; overflow-wrap: anywhere; }} .fila small {{ color: #777; margin-left: 8px; }}
.fila button {{ height: 32px; padding: 0 14px; font-size: 13px; }}
.si {{ color: #1e7d34; }} .no {{ color: #b3261e; }}
.casillas label {{ display: flex; gap: 10px; align-items: center; margin: 8px 0; cursor: pointer; }}
.casillas input {{ width: 16px; height: 16px; accent-color: #111; }}
@media (prefers-color-scheme: dark) {{
  .aj-form input {{ background: #2c2c2f; border-color: #46464a; color: #ececea; }}
  .aj-form input:focus {{ border-color: #d8d8d6; }}
  button {{ background: #ececea; color: #111; }}
  button.sec {{ background: #38383b; color: #e8e8e6; }}
  ol {{ color: #d0d0ce; }} .nota {{ color: #9a9a9a; }}
  .filas {{ border-color: #3a3a3d; }} .fila {{ border-top-color: #313134; }} .fila small {{ color: #9a9a9a; }}
  .si {{ color: #7dd37f; }} .no {{ color: #f28b82; }}
  .casillas input {{ accent-color: #ececea; }}
}}
</style></head>
<body>{cab}<main>
{aviso}
<h1>Ajustes del buscador</h1>
<p>{estado}</p>
<form class="aj-form" method="post" action="/ajustes" autocomplete="off">
  <input type="password" name="clave" placeholder="Pega aquí tu clave de Brave Search API">
  <button type="submit" name="accion" value="guardar">Guardar</button>
</form>
<form method="post" action="/ajustes" style="display:flex;gap:10px">
  <button class="sec" type="submit" name="accion" value="borrar">Borrar clave</button>
</form>
<h2>Cómo conseguir la clave</h2>
<ol>
  <li>Entra en <a href="https://brave.com/search/api/">brave.com/search/api</a> y crea una cuenta.</li>
  <li>Elige un plan (mira cuántas búsquedas gratis incluye).</li>
  <li>En el panel, crea una "API key" y cópiala.</li>
  <li>Pégala arriba y pulsa <b>Guardar</b>.</li>
</ol>
<p class="nota" style="margin-top:18px">La clave se guarda solo en este PC, en {ruta}.<br>
Si se acaba el cupo del mes o no hay conexión con la API, Berners usa DuckDuckGo automáticamente.</p>

<h1 style="margin-top:44px">Privacidad y seguridad</h1>

<h2>Sitios protegidos</h2>
<p>Cada sitio protegido funciona en su propio proceso, separado del resto de webs. Así una página
maliciosa no puede llegar a los datos de tu banco o tu correo. Cuando escribes una contraseña en un sitio nuevo,
Berners lo protege solo. Los cambios se aplican la próxima vez que abras Berners.</p>
{protegidos}
<form class="aj-form" method="post" action="/ajustes" autocomplete="off">
  <input name="sitio" placeholder="Añadir un sitio, por ejemplo mibanco.com">
  <button type="submit" name="accion" value="agregar_protegido">Proteger</button>
</form>
<p class="nota">Protegidos siempre: {predeterminados}.</p>

<h2>Permisos de los sitios</h2>
{permisos}

<h2>Borrar datos de navegación</h2>
<form method="post" action="/ajustes" class="casillas">
  <label><input type="checkbox" name="historial" value="1" checked> Historial de búsquedas y sitios visitados</label>
  <label><input type="checkbox" name="cache" value="1" checked> Caché (imágenes y archivos guardados para abrir más rápido)</label>
  <label><input type="checkbox" name="sitios" value="1"> Cookies y datos de los sitios (cierra tus sesiones en todas las webs)</label>
  <label><input type="checkbox" name="permisos" value="1"> Permisos que has dado o bloqueado</label>
  <button type="submit" name="accion" value="borrar_datos" style="margin-top:12px">Borrar datos</button>
</form>
</main></body></html>"#,
        cab = cabecera(""),
        protegidos = lista_protegidos(),
        predeterminados = esc(&privacidad::PREDETERMINADOS.join(", ")),
        permisos = lista_permisos(),
        ruta = esc(&archivo_clave().display().to_string()),
    )
}

fn lista_protegidos() -> String {
    let lista = privacidad::aprendidos();
    if lista.is_empty() {
        return r#"<p class="nota" style="margin-top:10px">Todavía no has protegido ningún sitio aparte de los de siempre.</p>"#.into();
    }
    let filas: String = lista
        .iter()
        .map(|d| {
            format!(
                r#"<form class="fila" method="post" action="/ajustes"><span>{d}</span><input type="hidden" name="sitio" value="{d}"><button class="sec" type="submit" name="accion" value="quitar_protegido">Quitar</button></form>"#,
                d = esc(d)
            )
        })
        .collect();
    format!(r#"<div class="filas">{filas}</div>"#)
}

fn lista_permisos() -> String {
    let lista = privacidad::permisos_guardados();
    if lista.is_empty() {
        return r#"<p>Ningún sitio te ha pedido permisos todavía. Cuando una web quiera usar tu cámara, micrófono,
ubicación o notificaciones, Berners te preguntará y recordará lo que elijas.</p>"#
            .into();
    }
    let filas: String = lista
        .iter()
        .map(|(origen, tipo, si)| {
            let host = origen.split_once("://").map_or(origen.as_str(), |(_, h)| h);
            format!(
                r#"<form class="fila" method="post" action="/ajustes"><span>{host} <small>{nombre}</small></span><b class="{clase}">{estado}</b><input type="hidden" name="origen" value="{origen}"><input type="hidden" name="tipo" value="{tipo}"><button class="sec" type="submit" name="accion" value="quitar_permiso">Quitar</button></form>"#,
                host = esc(host),
                nombre = privacidad::nombre(tipo),
                clase = if *si { "si" } else { "no" },
                estado = if *si { "Permitido" } else { "Bloqueado" },
                origen = esc(origen),
                tipo = esc(tipo),
            )
        })
        .collect();
    format!(r#"<div class="filas">{filas}</div>"#)
}

fn redirigir(url: &str) -> String {
    format!(
        "<!DOCTYPE html><meta charset=utf-8><script>location.replace({})</script>",
        texto_js(url)
    )
}

fn json(cuerpo: String) -> Response<Vec<u8>> {
    Response::builder()
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(cuerpo.into_bytes())
        .unwrap()
}

fn html(cuerpo: String) -> Response<Vec<u8>> {
    Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(cuerpo.into_bytes())
        .unwrap()
}

// ---------------------------------------------------------------------------
// Sugerencias e historial

fn sugerir(q: &str, con_web: bool, con_local: bool) -> String {
    let escrito = q.trim().to_lowercase();
    let (historial, sitios) = if con_local {
        let historial: Vec<String> = leer_historial()
            .into_iter()
            .filter(|h| escrito.is_empty() || h.to_lowercase().starts_with(&escrito))
            .take(if escrito.is_empty() { 6 } else { 3 })
            .collect();
        let sitios: Vec<Value> = sitios_para(&escrito)
            .into_iter()
            .map(|s| serde_json::json!({ "url": s.url, "titulo": s.titulo }))
            .collect();
        (historial, sitios)
    } else {
        (Vec::new(), Vec::new())
    };
    let web = if con_web && !escrito.is_empty() { sugerencias_web(q.trim()) } else { Vec::new() };
    serde_json::json!({ "historial": historial, "web": web, "sitios": sitios }).to_string()
}

// --- Sitios visitados (para sugerir "web.whatsapp.com" al escribir "web.wh") ---

const MAX_SITIOS: usize = 500;

struct Sitio {
    visitas: u32,
    url: String,
    titulo: String,
}

fn archivo_sitios() -> PathBuf {
    archivo_clave().with_file_name("sitios.txt")
}

fn leer_sitios() -> Vec<Sitio> {
    std::fs::read_to_string(archivo_sitios())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, '\t');
            Some(Sitio {
                visitas: p.next()?.parse().ok()?,
                url: p.next()?.to_string(),
                titulo: p.next().unwrap_or("").to_string(),
            })
        })
        .collect()
}

fn escribir_sitios(sitios: &[Sitio]) {
    let ruta = archivo_sitios();
    if let Some(dir) = ruta.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let texto: Vec<String> = sitios
        .iter()
        .map(|s| format!("{}\t{}\t{}", s.visitas, s.url, s.titulo.replace(['\t', '\n', '\r'], " ")))
        .collect();
    let _ = std::fs::write(ruta, texto.join("\n"));
}

/// "https://www.web.whatsapp.com/x" -> "web.whatsapp.com"
fn dominio(url: &str) -> String {
    let resto = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let h = resto.split(['/', '?', '#']).next().unwrap_or("").to_lowercase();
    h.strip_prefix("www.").map(str::to_string).unwrap_or(h)
}

fn sin_fragmento(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

fn se_guarda(url: &str) -> bool {
    !privacidad::privada()
        && (url.starts_with("https://") || url.starts_with("http://"))
        && !url.starts_with(INICIO)
        && dominio(url) != "html.duckduckgo.com"
}

/// Se llama cada vez que termina de cargar una pagina.
pub fn registrar_visita(url: &str, titulo: &str) {
    if !se_guarda(url) {
        return;
    }
    let url = sin_fragmento(url);
    let mut sitios = leer_sitios();
    if let Some(s) = sitios.iter_mut().find(|s| s.url == url) {
        s.visitas += 1;
        if !titulo.trim().is_empty() {
            s.titulo = titulo.trim().to_string();
        }
    } else {
        sitios.push(Sitio { visitas: 1, url: url.to_string(), titulo: titulo.trim().to_string() });
        if sitios.len() > MAX_SITIOS {
            // Se olvida el sitio menos visitado (el mas antiguo si hay empate).
            if let Some(i) = (0..sitios.len()).min_by_key(|&i| sitios[i].visitas) {
                sitios.remove(i);
            }
        }
    }
    escribir_sitios(&sitios);
}

/// El titulo suele llegar despues de la carga: se actualiza aparte.
pub fn titular_visita(url: &str, titulo: &str) {
    let titulo = titulo.trim();
    if titulo.is_empty() || !se_guarda(url) {
        return;
    }
    let url = sin_fragmento(url);
    let mut sitios = leer_sitios();
    if let Some(s) = sitios.iter_mut().find(|s| s.url == url) {
        if s.titulo != titulo {
            s.titulo = titulo.to_string();
            escribir_sitios(&sitios);
        }
    }
}

fn quitar_visita(url: &str) {
    let mut sitios = leer_sitios();
    let antes = sitios.len();
    sitios.retain(|s| s.url != url);
    if sitios.len() != antes {
        escribir_sitios(&sitios);
    }
}

// --- Accesos directos de la portada: los sitios que mas visitas ---

/// Cuantos accesos directos salen en la portada.
const MAX_FRECUENTES: usize = 8;

/// Nombre corto de un sitio: "youtube.com" -> "youtube", "es.wikipedia.org" -> "wikipedia".
/// Sirve para agrupar (www.google.com y mail.google.com son el mismo acceso) y como etiqueta.
fn nombre_sitio(url: &str) -> String {
    let d = dominio(url);
    // Una IP (127.0.0.1:8000) se queda tal cual.
    if d.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ':') {
        return d;
    }
    let partes: Vec<&str> = d.split('.').collect();
    match partes.len() {
        0 | 1 => d.clone(),
        // "algo.co.uk", "algo.com.mx": el nombre es el de antes de los dos ultimos.
        n if n >= 3 && partes[n - 2].len() <= 3 && partes[n - 1].len() == 2 => partes[n - 3].to_string(),
        n => partes[n - 2].to_string(),
    }
}

/// Los sitios mas visitados, uno por nombre: [{nombre, url}] con la direccion de su portada.
fn frecuentes() -> String {
    let mut grupos: Vec<(String, u32, u32, String)> = Vec::new(); // nombre, total, mejor, origen
    for s in leer_sitios() {
        let nombre = nombre_sitio(&s.url);
        if nombre.is_empty() {
            continue;
        }
        let origen = privacidad::origen(&s.url);
        match grupos.iter_mut().find(|g| g.0 == nombre) {
            Some(g) => {
                g.1 += s.visitas;
                // La direccion es la del host mas visitado de ese sitio (mail.google.com...).
                if s.visitas > g.2 {
                    g.2 = s.visitas;
                    g.3 = origen;
                }
            }
            None => grupos.push((nombre, s.visitas, s.visitas, origen)),
        }
    }
    grupos.sort_by(|a, b| b.1.cmp(&a.1));
    let lista: Vec<Value> = grupos
        .into_iter()
        .take(MAX_FRECUENTES)
        .map(|(nombre, _, _, origen)| serde_json::json!({ "nombre": nombre, "url": format!("{origen}/") }))
        .collect();
    Value::Array(lista).to_string()
}

/// Quita un acceso directo: olvida todas las visitas de ese sitio.
fn quitar_frecuente(nombre: &str) {
    let mut sitios = leer_sitios();
    let antes = sitios.len();
    sitios.retain(|s| nombre_sitio(&s.url) != nombre);
    if sitios.len() != antes {
        escribir_sitios(&sitios);
    }
}

fn sitios_para(escrito: &str) -> Vec<Sitio> {
    if escrito.is_empty() {
        return Vec::new();
    }
    let mut candidatos: Vec<(u8, Sitio)> = leer_sitios()
        .into_iter()
        .filter_map(|s| {
            let d = dominio(&s.url);
            let sin_esquema = s.url.split_once("://").map(|(_, r)| r).unwrap_or(&s.url).to_lowercase();
            let sin_esquema = sin_esquema.strip_prefix("www.").unwrap_or(&sin_esquema).to_string();
            let puntos = if d.starts_with(escrito) {
                3
            } else if sin_esquema.starts_with(escrito) {
                2
            } else if sin_esquema.contains(escrito) || s.titulo.to_lowercase().contains(escrito) {
                1
            } else {
                0
            };
            (puntos > 0).then_some((puntos, s))
        })
        .collect();
    candidatos.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.visitas.cmp(&a.1.visitas)));
    // Una sola entrada por dominio cuando coincide el dominio (como Brave).
    let mut vistos = std::collections::HashSet::new();
    candidatos
        .into_iter()
        .filter(|(p, s)| *p < 3 || vistos.insert(dominio(&s.url)))
        .map(|(_, s)| s)
        .take(4)
        .collect()
}

fn sugerencias_web(q: &str) -> Vec<String> {
    let respuesta = agente()
        .get(SUGERENCIAS)
        .query("q", q)
        .query("type", "list")
        .config()
        .timeout_global(Some(Duration::from_secs(2)))
        .build()
        .call();
    let Ok(mut respuesta) = respuesta else { return Vec::new() };
    if respuesta.status().as_u16() != 200 {
        return Vec::new();
    }
    // Formato: ["lo que escribiste", ["sugerencia 1", "sugerencia 2", ...]]
    respuesta
        .body_mut()
        .read_to_string()
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get(1).and_then(|l| l.as_array()).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|s| s.as_str().map(str::to_string))
        .take(8)
        .collect()
}

fn archivo_historial() -> PathBuf {
    archivo_clave().with_file_name("historial.txt")
}

fn leer_historial() -> Vec<String> {
    std::fs::read_to_string(archivo_historial())
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn escribir_historial(lista: &[String]) {
    let ruta = archivo_historial();
    if let Some(dir) = ruta.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(ruta, lista.join("\n"));
}

/// Guarda una busqueda arriba del todo (sin repetidas).
fn agregar_historial(q: &str) {
    if privacidad::privada() {
        return;
    }
    let q = q.replace(['\r', '\n'], " ").trim().to_string();
    let mut lista = leer_historial();
    lista.retain(|h| !h.eq_ignore_ascii_case(&q));
    lista.insert(0, q);
    lista.truncate(MAX_HISTORIAL);
    escribir_historial(&lista);
}

fn quitar_historial(q: &str) {
    let mut lista = leer_historial();
    lista.retain(|h| h != q.trim());
    escribir_historial(&lista);
}

// ---------------------------------------------------------------------------
// Clave

fn archivo_clave() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Berners")
        .join("clave-brave.txt")
}

fn leer_clave() -> Option<String> {
    if let Ok(c) = std::env::var("BRAVE_SEARCH_API_KEY") {
        if !c.trim().is_empty() {
            return Some(c.trim().to_string());
        }
    }
    std::fs::read_to_string(archivo_clave())
        .ok()
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
}

fn guardar_clave(clave: &str) -> std::io::Result<()> {
    let ruta = archivo_clave();
    if let Some(dir) = ruta.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(ruta, clave)
}

// ---------------------------------------------------------------------------
// Utilidades

/// Evita que otras webs usen tu cupo de busquedas abriendo /buscar por detras.
fn peticion_propia(req: &Request<Vec<u8>>) -> bool {
    match req.headers().get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        Some(v) => v == "same-origin" || v == "none",
        None => true,
    }
}

fn parametro(consulta: &str, nombre: &str) -> String {
    consulta
        .split('&')
        .find_map(|par| {
            let (k, v) = par.split_once('=').unwrap_or((par, ""));
            (k == nombre).then(|| decodificar(v))
        })
        .unwrap_or_default()
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Quita etiquetas y entidades HTML que trae la API, dejando texto plano.
/// Cambia las rayas largas por un guion normal.
fn sin_rayas(s: &str) -> String {
    s.replace(['\u{2014}', '\u{2013}'], "-")
}

fn limpiar(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut dentro = false;
    for c in s.chars() {
        match c {
            '<' => dentro = true,
            '>' if dentro => dentro = false,
            c if !dentro => out.push(c),
            _ => {}
        }
    }
    out.replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// Texto seguro conservando solo las negritas que marca la API.
fn con_negritas(s: &str) -> String {
    let marcado = s.replace("<strong>", "\u{1}").replace("</strong>", "\u{2}");
    esc(&limpiar(&marcado))
        .replace('\u{1}', "<b>")
        .replace('\u{2}', "</b>")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const EJEMPLO: &str = r#"{
      "query": {"original": "tim berners lee", "more_results_available": true},
      "web": {"results": [
        {"title": "<strong>Tim Berners-Lee</strong> - Wikipedia, la enciclopedia libre",
         "url": "https://es.wikipedia.org/wiki/Tim_Berners-Lee",
         "description": "Sir <strong>Timothy John Berners-Lee</strong> es un científico de la computación británico, conocido por ser el padre de la World Wide Web.",
         "profile": {"name": "Wikipedia"}, "meta_url": {"hostname": "es.wikipedia.org"}},
        {"title": "Tim Berners-Lee &amp; the W3C",
         "url": "https://www.w3.org/People/Berners-Lee/",
         "description": "Fundador del World Wide Web Consortium (W3C).",
         "age": "3 de marzo de 2024",
         "profile": {"name": "W3C"}},
        {"title": "Malicioso", "url": "javascript:alert(1)", "description": "no debe salir"},
        {"title": "<script>alert(1)</script>", "url": "https://ejemplo.com/", "description": "<img src=x onerror=alert(1)>"}
      ]}
    }"#;

    #[test]
    fn interpreta_y_dibuja_resultados() {
        let Respuesta::Resultados(lista, hay_mas) = interpretar(EJEMPLO).unwrap() else { panic!() };
        assert_eq!(lista.len(), 3, "el enlace javascript: debe descartarse");
        assert!(hay_mas);
        let html = pagina_resultados("tim berners lee", 0, &lista, hay_mas);
        assert!(html.contains("<b>Tim Berners-Lee</b>"));
        assert!(html.contains("Tim Berners-Lee &amp; the W3C"));
        assert!(!html.contains("<script>alert"));
        assert!(!html.contains("<img src=x"));
        assert!(!html.contains("javascript:"));
        assert!(html.contains("Siguiente"));
        if let Ok(ruta) = std::env::var("BERNERS_MUESTRA") {
            std::fs::write(ruta, html.replace("/logo.png", "logo.png")).unwrap();
        }
    }

    #[test]
    #[ignore]
    fn sugerencias_reales() {
        let s = sugerir("wiki", true, true);
        println!("SUGERIR => {s}");
        assert!(s.contains("wikipedia"));
    }

    #[test]
    fn nombre_corto_de_los_sitios() {
        assert_eq!(nombre_sitio("https://www.youtube.com/watch?v=1"), "youtube");
        assert_eq!(nombre_sitio("https://es.wikipedia.org/wiki/Rust"), "wikipedia");
        assert_eq!(nombre_sitio("https://mail.google.com/mail/u/0/"), "google");
        assert_eq!(nombre_sitio("https://www.bbc.co.uk/news"), "bbc");
        assert_eq!(nombre_sitio("https://www.mercadolibre.com.mx/"), "mercadolibre");
        assert_eq!(nombre_sitio("http://localhost:8000/"), "localhost:8000");
        assert_eq!(nombre_sitio("http://127.0.0.1:8000/admin"), "127.0.0.1:8000");
    }

    #[test]
    fn lee_parametros() {
        assert_eq!(parametro("q=hola+mundo%21&p=2", "q"), "hola mundo!");
        assert_eq!(parametro("q=hola&p=2", "p"), "2");
        assert_eq!(parametro("accion=borrar", "clave"), "");
    }
}