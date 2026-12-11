// Privacidad y seguridad de Berners:
//  - Sitios protegidos: corren en su propio proceso, separados del resto de webs
//    (asi una pagina maliciosa no puede leer la memoria de tu banco o tu correo).
//  - Permisos por sitio (camara, microfono, ubicacion...) que tu decides y Berners recuerda.
//  - Ventana privada: no guarda historial, sesion, permisos ni sitios aprendidos.
//
// Todo se guarda en texto simple en %LOCALAPPDATA%\Berners.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

static PRIVADA: AtomicBool = AtomicBool::new(false);

pub fn marcar_privada() {
    PRIVADA.store(true, Ordering::Relaxed);
}

/// Esta ventana es privada: no se escribe nada en disco.
pub fn privada() -> bool {
    PRIVADA.load(Ordering::Relaxed)
}

fn carpeta() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Berners")
}

// ---------------------------------------------------------------------------
// Sitios protegidos

/// Cuentas, correo, redes, pagos y bancos conocidos. El resto lo aprende Berners
/// la primera vez que escribes una contrasena en un sitio.
pub const PREDETERMINADOS: &[&str] = &[
    "google.com", "youtube.com", "live.com", "microsoft.com", "microsoftonline.com", "outlook.com",
    "office.com", "apple.com", "icloud.com", "yahoo.com", "proton.me", "facebook.com",
    "instagram.com", "whatsapp.com", "messenger.com", "x.com", "twitter.com", "linkedin.com",
    "tiktok.com", "discord.com", "telegram.org", "github.com", "amazon.com", "mercadolibre.com",
    "paypal.com", "stripe.com", "binance.com", "coinbase.com", "netflix.com", "spotify.com",
];

fn archivo_protegidos() -> PathBuf {
    carpeta().join("protegidos.txt")
}

/// Sitios que Berners aprendio (o que anadiste en Ajustes).
pub fn aprendidos() -> Vec<String> {
    std::fs::read_to_string(archivo_protegidos())
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_lowercase())
        .filter(|l| l.contains('.') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        .collect()
}

pub fn todos() -> Vec<String> {
    let mut lista: Vec<String> = PREDETERMINADOS.iter().map(|s| s.to_string()).collect();
    for d in aprendidos() {
        if !lista.contains(&d) {
            lista.push(d);
        }
    }
    lista
}

/// Opcion del motor que pone cada sitio protegido en su propio proceso.
/// Las paginas de Berners (la barra, la portada, Ajustes) tambien van aparte: todas las webs
/// comparten un solo proceso, y si una pesada esta cargando, la barra dejaba de responder.
pub fn argumento_motor() -> String {
    let mut lista: Vec<String> = vec![super::INICIO.trim_end_matches('/').to_string()];
    lista.extend(todos().iter().map(|d| format!("https://{d}")));
    format!("--isolate-origins={}", lista.join(","))
}

/// "mail.google.com" -> "google.com", "www.bancolombia.com.co" -> "bancolombia.com.co".
pub fn dominio(host: &str) -> String {
    let host = host.trim_end_matches('.').to_lowercase();
    let partes: Vec<&str> = host.split('.').collect();
    let n = partes.len();
    if n <= 2 || partes.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
        return host;
    }
    let compuesto = partes[n - 1].len() == 2
        && matches!(partes[n - 2], "com" | "co" | "org" | "net" | "gob" | "gov" | "edu" | "ac" | "or" | "ne" | "go" | "mil");
    let k = if compuesto { 3 } else { 2 };
    partes[n - k..].join(".")
}

fn host_de(url: &str) -> Option<&str> {
    let resto = url.strip_prefix("https://")?;
    let fin = resto.find(['/', '?', '#']).unwrap_or(resto.len());
    let host = &resto[..fin];
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = host.split(':').next().unwrap_or(host);
    let valido = !host.is_empty() && host.contains('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    valido.then_some(host)
}

/// Normaliza lo que escribes en Ajustes ("https://www.mibanco.com/login" -> "mibanco.com").
pub fn limpiar_sitio(texto: &str) -> Option<String> {
    let t = texto.trim().to_lowercase();
    let t = t.strip_prefix("http://").unwrap_or(&t).to_string();
    let url = if t.starts_with("https://") { t } else { format!("https://{t}") };
    host_de(&url).map(dominio)
}

/// Escribiste una contrasena en esta pagina: su sitio queda protegido
/// (desde la proxima vez que abras Berners). Devuelve el dominio si es nuevo.
pub fn aprender(url: &str) -> Option<String> {
    if privada() {
        return None;
    }
    let d = dominio(host_de(url)?);
    if todos().contains(&d) {
        return None;
    }
    agregar(&d);
    Some(d)
}

pub fn agregar(d: &str) {
    let mut lista = aprendidos();
    if !lista.iter().any(|x| x == d) && !PREDETERMINADOS.contains(&d) {
        lista.push(d.to_string());
        let _ = std::fs::write(archivo_protegidos(), lista.join("\n") + "\n");
    }
}

pub fn quitar(d: &str) {
    let lista: Vec<String> = aprendidos().into_iter().filter(|x| x != d).collect();
    let _ = std::fs::write(archivo_protegidos(), lista.join("\n") + "\n");
}

// ---------------------------------------------------------------------------
// Permisos por sitio:  origen<TAB>permiso<TAB>si|no

fn archivo_permisos() -> PathBuf {
    carpeta().join("permisos.txt")
}

/// "https://web.whatsapp.com/abc" -> "https://web.whatsapp.com"
pub fn origen(url: &str) -> String {
    let (esquema, resto) = url.split_once("://").unwrap_or(("", url));
    let fin = resto.find(['/', '?', '#']).unwrap_or(resto.len());
    format!("{esquema}://{}", &resto[..fin]).to_lowercase()
}

pub fn permiso(origen: &str, tipo: &str) -> Option<bool> {
    std::fs::read_to_string(archivo_permisos()).ok()?.lines().find_map(|l| {
        let mut c = l.split('\t');
        (c.next()? == origen && c.next()? == tipo).then(|| c.next() == Some("si"))
    })
}

pub fn guardar_permiso(origen: &str, tipo: &str, permitir: bool) {
    if privada() {
        return;
    }
    let previo = std::fs::read_to_string(archivo_permisos()).unwrap_or_default();
    let mut lineas: Vec<&str> = previo
        .lines()
        .filter(|l| !l.starts_with(&format!("{origen}\t{tipo}\t")))
        .collect();
    let nueva = format!("{origen}\t{tipo}\t{}", if permitir { "si" } else { "no" });
    lineas.push(&nueva);
    let _ = std::fs::write(archivo_permisos(), lineas.join("\n") + "\n");
}

/// (origen, permiso, permitido) de todo lo que has decidido.
pub fn permisos_guardados() -> Vec<(String, String, bool)> {
    std::fs::read_to_string(archivo_permisos())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut c = l.split('\t');
            Some((c.next()?.to_string(), c.next()?.to_string(), c.next()? == "si"))
        })
        .collect()
}

pub fn quitar_permiso(origen: &str, tipo: &str) {
    let previo = std::fs::read_to_string(archivo_permisos()).unwrap_or_default();
    let lineas: Vec<&str> = previo
        .lines()
        .filter(|l| !l.starts_with(&format!("{origen}\t{tipo}\t")))
        .collect();
    let _ = std::fs::write(archivo_permisos(), lineas.join("\n") + "\n");
}

pub fn borrar_permisos() {
    let _ = std::fs::remove_file(archivo_permisos());
}

/// Como se dice cada permiso en la ventanita ("web.whatsapp.com quiere ...").
pub fn frase(tipo: &str) -> &'static str {
    match tipo {
        "microfono" => "usar tu micrófono",
        "camara" => "usar tu cámara",
        "ubicacion" => "saber tu ubicación",
        "notificaciones" => "enviarte notificaciones",
        "portapapeles" => "ver lo que has copiado",
        "descargas" => "descargar varios archivos seguidos",
        "archivos" => "ver y cambiar archivos de tu PC",
        "sensores" => "usar los sensores de movimiento",
        "fuentes" => "ver las fuentes instaladas en tu PC",
        "midi" => "controlar tus aparatos MIDI",
        "ventanas" => "abrir y colocar ventanas en tus pantallas",
        _ => "usar una función de tu PC",
    }
}

pub fn nombre(tipo: &str) -> &'static str {
    match tipo {
        "microfono" => "Micrófono",
        "camara" => "Cámara",
        "ubicacion" => "Ubicación",
        "notificaciones" => "Notificaciones",
        "portapapeles" => "Portapapeles",
        "descargas" => "Descargas seguidas",
        "archivos" => "Archivos",
        "sensores" => "Sensores",
        "fuentes" => "Fuentes",
        "midi" => "MIDI",
        "ventanas" => "Ventanas",
        _ => "Otro",
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn saca_el_dominio() {
        assert_eq!(dominio("mail.google.com"), "google.com");
        assert_eq!(dominio("www.bancolombia.com.co"), "bancolombia.com.co");
        assert_eq!(dominio("web.whatsapp.com"), "whatsapp.com");
        assert_eq!(dominio("example.com"), "example.com");
        assert_eq!(dominio("192.168.1.1"), "192.168.1.1");
        assert_eq!(limpiar_sitio("https://www.MiBanco.com/login?x=1").as_deref(), Some("mibanco.com"));
        assert_eq!(limpiar_sitio("bbva.com.mx").as_deref(), Some("bbva.com.mx"));
        assert_eq!(limpiar_sitio("no es un sitio"), None);
        assert_eq!(origen("https://Web.WhatsApp.com/abc?x"), "https://web.whatsapp.com");
    }

    #[test]
    fn solo_aprende_https() {
        assert!(host_de("http://banco.com/").is_none());
        assert_eq!(host_de("https://user@banco.com:443/x"), Some("banco.com"));
    }
}
