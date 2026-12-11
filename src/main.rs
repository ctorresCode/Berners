// Berners: un navegador minimo, pensado para consumir la menor RAM posible.
// En honor a Tim Berners-Lee, creador de la World Wide Web.
//
// Como ahorra memoria:
//  - Usa el motor WebView2 que ya viene con Windows (no carga un Chromium extra).
//  - Opciones del motor para reducir procesos y servicios en segundo plano.
//  - Bloquea anuncios y rastreadores (lo que mas RAM gasta en las webs).
//  - Sin GPU por defecto y un unico proceso para dibujar las paginas.
//  - Pestanas dormidas: las que no miras liberan memoria al momento, y si pasan
//    15 minutos sin usarse se "descartan" (solo queda su direccion y su miniatura).
//  - Al minimizar, le pide al motor que libere toda la memoria que pueda.
//  - Al abrirlo recupera las pestanas de la vez anterior, pero solo carga la que estabas viendo.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod buscador;
mod privacidad;
mod sesion;

use std::time::{Duration, Instant};

use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Icon, Theme, Window, WindowBuilder},
};
use wry::{
    MemoryUsageLevel, NewWindowResponse, PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder,
    WebViewBuilderExtWindows, WebViewExtWindows, http::Request,
};

const INICIO: &str = "http://berners.localhost/";
const ALTO_BARRA: f64 = 40.0;
/// Una pestana que no miras durante este tiempo se descarta para liberar su memoria.
const DESCARTAR_TRAS: Duration = Duration::from_secs(15 * 60);
/// Cada cuanto se revisan las pestanas dormidas.
const REPASO: Duration = Duration::from_secs(60);

const HTML_INICIO: &str = include_str!("../assets/inicio.html");
const HTML_BARRA: &str = include_str!("../assets/barra.html");
const LOGO: &[u8] = include_bytes!("../assets/logo.png");

// Opciones del motor para gastar menos memoria. Todas las vistas (barra y pestanas)
// usan exactamente las mismas, asi comparten un unico proceso del navegador.
// Medido en es.wikipedia.org: 281 MB con la configuracion normal -> 161 MB con esta.
const ARGS_MOTOR: &str = concat!(
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,",
    "BackForwardCache,SpareRendererForSitePerProcess,IsolateOrigins,site-per-process,",
    "Translate,MediaRouter,OptimizationHints,AutofillServerCommunication ",
    "--disable-site-isolation-trials ",
    "--enable-features=NetworkServiceInProcess2 ",
    "--renderer-process-limit=1 ",
    "--disable-background-networking ",
    "--disable-component-update ",
    "--disable-sync ",
    "--disable-default-apps ",
    "--disable-breakpad ",
    "--no-pings ",
    "--metrics-recording-only"
);

// Dominios de anuncios y rastreo que se bloquean.
const BLOQUEADOS: &[&str] = &[
    "doubleclick.net", "googlesyndication.com", "googleadservices.com",
    "google-analytics.com", "googletagmanager.com", "googletagservices.com",
    "adservice.google.com", "amazon-adsystem.com", "adnxs.com", "adsrvr.org",
    "criteo.com", "criteo.net", "taboola.com", "outbrain.com",
    "scorecardresearch.com", "quantserve.com", "moatads.com",
    "rubiconproject.com", "pubmatic.com", "openx.net", "casalemedia.com",
    "advertising.com", "smartadserver.com", "yieldmo.com", "33across.com",
    "teads.tv", "adform.net", "bidswitch.net", "sharethrough.com",
    "media.net", "zedo.com", "popads.net", "propellerads.com", "exoclick.com",
    "hotjar.com", "mouseflow.com", "connect.facebook.net", "ads-twitter.com",
    "ads.linkedin.com", "analytics.tiktok.com", "bat.bing.com", "clarity.ms",
    "chartbeat.com", "adsafeprotected.com", "doubleverify.com",
    "serving-sys.com", "2mdn.net", "mgid.com", "revcontent.com",
    "adcolony.com", "applovin.com", "unityads.unity3d.com", "onesignal.com",
    "pushwoosh.com", "mc.yandex.ru",
];

/// Atajos de teclado (funcionan en cualquier web y en la barra).
#[derive(Clone, Copy)]
enum Atajo {
    /// Ctrl+L
    Barra,
    /// Ctrl+T
    Nueva,
    /// Ctrl+W
    Cerrar,
    /// Ctrl+Tab
    Pestanas,
    /// Ctrl+Shift+N
    Privada,
    /// Ctrl+Shift+T
    Reabrir,
    /// Alt+1..8 (la pestana N) y Alt+9 (la ultima)
    Ir(usize),
    /// Ctrl+AvPag / Ctrl+RePag: la siguiente (+1) o la anterior (-1)
    Mover(i32),
    /// Esc: para la carga (si la pagina esta cargando)
    Detener,
    /// Se pulso Alt (solo): se abre la vista de pestanas (numero de pulsacion).
    MantenerAlt(u64),
    /// Con Alt pulsado y la vista abierta: flecha para elegir pestana.
    Flecha(&'static str),
    /// Se solto Alt con la vista abierta por Alt: se entra en la pestana elegida.
    SoltarAlt,
}
/// Cuantas pestanas cerradas se recuerdan para Ctrl+Shift+T.
const MAX_CERRADAS: usize = 25;

enum Evento {
    Url(u32, String),
    Titulo(u32, String),
    Cargando(u32, bool),
    /// Una pagina termino de cargar (para recordar los sitios visitados).
    Cargada(u32, String),
    /// Una web pidio abrir una ventana nueva: se abre en otra pestana.
    Abrir(String),
    /// Mensaje de la barra (botones, direccion escrita, vista de pestanas...).
    Barra(String),
    /// La barra pide crecer para mostrar sus sugerencias.
    AltoBarra(ListaBarra),
    Atajo(Atajo),
    /// Captura de una pestana (JPEG) para su miniatura.
    Miniatura(u32, Option<Vec<u8>>),
    /// Una web pide un permiso (numero de la peticion, origen, permiso).
    Permiso(u64, String, String),
    /// Se escribio una contrasena en esta direccion.
    Clave(String),
    /// Desde Ajustes: borrar cookies y datos de sitios / cache.
    BorrarDatos { sitios: bool, cache: bool },
    /// Se abrio Berners otra vez: lo pedido va en una pestana de esta ventana.
    Externo(String),
    /// Ya se puede ensenar la pestana que se preparaba (ver PorRevelar): id y turno.
    Revelar(u32, u64),
}

/// Lo que se inyecta en cada pagina: avisa a Berners cuando escribes una contrasena
/// (solo en https y en la pagina principal) para proteger ese sitio. No lee la contrasena.
const JS_CLAVE: &str = r#"(() => {
  if (window.top !== window || location.protocol !== 'https:') return;
  let hecho = false;
  addEventListener('input', e => {
    const t = e.target;
    if (!hecho && t && t.type === 'password' && t.value) {
      hecho = true;
      try { window.ipc.postMessage('clave'); } catch (_) {}
    }
  }, true);
})();"#;

/// Donde esta la lista de sugerencias de la barra (en pixeles CSS).
#[derive(Clone, Copy, Default)]
struct ListaBarra {
    fondo: f64,
    izquierda: f64,
    ancho: f64,
}

impl ListaBarra {
    /// "alto:fondo;izquierda;ancho"  o  "alto:0"
    fn leer(texto: &str) -> Self {
        let mut n = texto.split(';').map(|v| v.parse::<f64>().unwrap_or(0.0));
        ListaBarra {
            fondo: n.next().unwrap_or(0.0),
            izquierda: n.next().unwrap_or(0.0),
            ancho: n.next().unwrap_or(0.0),
        }
    }
}

struct Pestana {
    id: u32,
    /// None = pestana descartada (dormida del todo): se vuelve a cargar al abrirla.
    vista: Option<WebView>,
    url: String,
    titulo: String,
    cargando: bool,
    /// Desde cuando no la miras (None = es la que estas viendo).
    oculta_desde: Option<Instant>,
}

struct Navegador {
    ventana: Window,
    barra: WebView,
    contexto: WebContext,
    args_motor: String,
    proxy: EventLoopProxy<Evento>,
    pestanas: Vec<Pestana>,
    activa: usize,
    siguiente_id: u32,
    lista_barra: ListaBarra,
    /// Se esta mostrando la vista de todas las pestanas.
    en_vista: bool,
    minimizada: bool,
    ultimo_repaso: Instant,
    /// Lo ultimo que se escribio en sesion.txt (para no escribir si nada cambio).
    sesion_guardada: String,
    /// Tema elegido: None = el de Windows, Some(true) = oscuro, Some(false) = claro.
    tema: Option<bool>,
    /// Ventana privada: pestanas InPrivate y nada se guarda en disco.
    privada: bool,
    /// Ya habia otra ventana de Berners abierta: esta no recupera ni guarda pestanas
    /// (si no, las dos se pisarian el archivo de la sesion).
    sin_sesion: bool,
    /// Pestanas cerradas (direccion, titulo), la ultima al final: Ctrl+Shift+T las reabre.
    cerradas: Vec<(String, String)>,
    /// Pestana cuyo motor acaba de arrancar: esta oculta hasta que cargue.
    por_revelar: Option<PorRevelar>,
    /// La pestana que se acaba de cerrar, que tapa mientras se prepara la siguiente.
    tapa_cerrada: Option<WebView>,
    /// Cuenta las preparaciones: un aviso de una preparacion vieja no ensena la actual.
    turno_revelar: u64,
}

/// Una pestana recien creada (nueva o que estaba descartada) no se ensena enseguida: los
/// primeros fotogramas del motor salen rotos (franjas negras, un recuadro blanco, la pagina
/// movida). Se prepara oculta, debajo de lo que ya se ve, y se ensena cuando ya cargo.
struct PorRevelar {
    id: u32,
    turno: u64,
    /// La pestana que se seguia viendo mientras tanto (se duerme al ensenar la nueva).
    anterior: Option<u32>,
    creada: Instant,
    /// Se eligio desde la vista de pestanas: al ensenarla se quita la vista.
    cerrar_vista: bool,
    /// Su motor acaba de arrancar (se ensena al cargar). Si no, estaba dormida y se ensena
    /// en cuanto termina de repintarse.
    por_carga: bool,
}

/// Lo minimo que una pestana recien creada se queda oculta, aunque cargue antes.
const REVELAR_MIN: Duration = Duration::from_millis(250);
/// Lo maximo: si tarda mas en cargar (una web lenta), se ensena igual.
const REVELAR_MAX: Duration = Duration::from_millis(1200);
/// Para una pestana dormida: lo maximo que se espera a que se repinte.
const REVELAR_DESPERTAR: Duration = Duration::from_millis(400);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let privada = args.iter().any(|a| a == "--privada");
    let texto: Vec<&str> = args.iter().filter(|a| !a.starts_with("--")).map(|a| a.as_str()).collect();
    let pedida = texto.join(" ");
    // Si Berners ya esta abierto, lo pedido se abre alli en una pestana nueva y este
    // se cierra sin crear ventana. Si la otra no contesta, se sigue como siempre.
    let primera = privada || motor::primera_ventana();
    if !primera && motor::enviar_a_la_abierta(&pedida) {
        return;
    }

    let event_loop = EventLoopBuilder::<Evento>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let ventana = WindowBuilder::new()
        .with_title("Berners")
        .with_inner_size(LogicalSize::new(1200.0, 800.0))
        .with_min_inner_size(LogicalSize::new(420.0, 300.0))
        .with_window_icon(icono())
        .build(&event_loop)
        .expect("no se pudo crear la ventana");

    let datos = std::env::var_os("LOCALAPPDATA")
        .map(|d| std::path::PathBuf::from(d).join("Berners"));
    let mut contexto = WebContext::new(datos);

    // Sin GPU se ahorran ~100 MB (dibuja el procesador). "berners.exe --gpu" la activa.
    let usar_gpu = args.iter().any(|a| a == "--gpu");
    if privada {
        privacidad::marcar_privada();
        ventana.set_title("Berners privada");
    }
    // Los sitios protegidos van cada uno en su propio proceso; el resto comparte uno solo.
    // Una ventana privada abierta desde Berners usa las mismas opciones que la ventana
    // principal (el motor exige que coincidan para compartir su proceso).
    let args_motor = match std::env::var("BERNERS_MOTOR") {
        Ok(a) if privada && !a.is_empty() => a,
        _ => {
            let base = if usar_gpu { ARGS_MOTOR.to_string() } else { format!("{ARGS_MOTOR} --disable-gpu") };
            format!("{base} {}", privacidad::argumento_motor())
        }
    };

    // --- Barra de direcciones (tambien dibuja la vista de pestanas) ---
    let (barra_rect, _) = medidas(&ventana);
    let p = proxy.clone();
    let barra = WebViewBuilder::new_with_web_context(&mut contexto)
        .with_additional_browser_args(args_motor.as_str())
        .with_bounds(barra_rect)
        .with_asynchronous_custom_protocol("berners".into(), |_id, req, resp| buscador::servir(req, resp))
        .with_url(format!("{INICIO}barra"))
        .with_initialization_script(if privada { "window.BERNERS_PRIVADA = true;" } else { "" })
        .with_default_context_menus(false)
        .with_hotkeys_zoom(false)
        .with_ipc_handler(move |req: Request<String>| {
            let msg = req.into_body();
            let ev = match msg.strip_prefix("alto:") {
                Some(alto) => Evento::AltoBarra(ListaBarra::leer(alto)),
                None => Evento::Barra(msg),
            };
            let _ = p.send_event(ev);
        })
        .build_as_child(&ventana)
        .expect("no se pudo crear la barra");
    motor::atajos(&barra, proxy.clone());

    let mut nav = Navegador {
        ventana,
        barra,
        contexto,
        args_motor,
        proxy,
        pestanas: Vec::new(),
        activa: 0,
        siguiente_id: 1,
        lista_barra: ListaBarra::default(),
        en_vista: false,
        minimizada: false,
        ultimo_repaso: Instant::now(),
        sesion_guardada: String::new(),
        tema: leer_tema(),
        privada,
        sin_sesion: privada || !primera,
        cerradas: Vec::new(),
        por_revelar: None,
        tapa_cerrada: None,
        turno_revelar: 0,
    };
    {
        // Ajustes (que sirve el buscador) pide borrar cookies o cache: lo hace el motor.
        let p = nav.proxy.clone();
        buscador::al_borrar_datos(move |sitios, cache| {
            let _ = p.send_event(Evento::BorrarDatos { sitios, cache });
        });
    }
    nav.aplicar_tema();
    if !nav.sin_sesion {
        motor::escuchar_otras(nav.proxy.clone());
    }
    if !nav.sin_sesion {
        nav.restaurar();
    }
    if !pedida.trim().is_empty() || nav.pestanas.is_empty() {
        // "berners.exe wikipedia.org" (o un enlace abierto desde otro programa) va en una pestana nueva.
        nav.nueva_pestana(&resolver(&pedida));
    }
    nav.guardar_sesion();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + REPASO);
        if nav.ultimo_repaso.elapsed() >= REPASO {
            nav.repasar();
        }

        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                nav.guardar_sesion();
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent { event: WindowEvent::Resized(tam), .. } => {
                nav.redimensionar(tam.width == 0 || tam.height == 0);
            }
            Event::UserEvent(ev) => nav.atender(ev),
            _ => {}
        }
    });
}

impl Navegador {
    fn atender(&mut self, ev: Evento) {
        // Solo estos eventos cambian las pestanas; los demas (cargando, miniaturas...) no.
        let cambia = matches!(
            ev,
            Evento::Url(..) | Evento::Titulo(..) | Evento::Abrir(_) | Evento::Atajo(_) | Evento::Barra(_) | Evento::Externo(_)
        );
        self.manejar(ev);
        if cambia {
            self.guardar_sesion();
        }
    }

    /// Recupera las pestanas de la vez anterior. Solo se carga la que estabas viendo;
    /// las demas quedan dormidas (sin gastar RAM) hasta que las abras.
    fn restaurar(&mut self) {
        let Some(s) = sesion::cargar() else { return };
        for g in s.pestanas {
            let id = self.siguiente_id;
            self.siguiente_id += 1;
            self.pestanas.push(Pestana {
                id,
                vista: None,
                url: g.url,
                titulo: g.titulo,
                cargando: false,
                oculta_desde: Some(Instant::now()),
            });
        }
        self.activa = usize::MAX;
        self.activar(s.activa);
    }

    fn oscuro(&self) -> bool {
        self.tema.unwrap_or(self.ventana.theme() == Theme::Dark)
    }

    /// Boton de la luna/sol: pasa de claro a oscuro y al reves, y lo recuerda.
    fn cambiar_tema(&mut self) {
        let oscuro_ahora = self.oscuro();
        self.tema = Some(!oscuro_ahora);
        if let Some(ruta) = archivo_tema() {
            let _ = std::fs::write(ruta, if oscuro_ahora { "claro" } else { "oscuro" });
        }
        self.aplicar_tema();
    }

    /// El tema lo aplica el motor a todo el perfil: la barra, las paginas de Berners
    /// y tambien las webs que tienen modo oscuro (YouTube, Wikipedia, GitHub...).
    fn aplicar_tema(&self) {
        motor::esquema(&self.barra, self.tema);
        // Las pestanas privadas usan otro perfil (InPrivate): hay que avisarlo aparte.
        for vista in self.pestanas.iter().filter_map(|p| p.vista.as_ref()) {
            motor::esquema(vista, self.tema);
        }
        self.ventana.set_theme(self.tema.map(|o| if o { Theme::Dark } else { Theme::Light }));
    }

    /// Abre otra ventana de Berners en modo privado (es otro programa: al cerrarla no queda nada).
    fn abrir_privada(&self) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe)
                .arg("--privada")
                .env("BERNERS_MOTOR", &self.args_motor)
                .spawn();
        }
    }

    fn guardar_sesion(&mut self) {
        if self.sin_sesion {
            return;
        }
        let t = sesion::texto(self.pestanas.iter().map(|p| (p.url.as_str(), p.titulo.as_str())), self.activa);
        if t != self.sesion_guardada {
            sesion::guardar(&t);
            self.sesion_guardada = t;
        }
    }

    fn manejar(&mut self, ev: Evento) {
        match ev {
            Evento::Url(id, url) => {
                let Some(i) = self.indice(id) else { return };
                // El titulo no se borra aqui: con las redirecciones (youtube.com -> www.youtube.com)
                // llega antes que la direccion final. Cada pagina nueva envia el suyo.
                self.pestanas[i].url = url;
                if i == self.activa {
                    self.mostrar_estado();
                }
            }
            Evento::Titulo(id, t) => {
                let Some(i) = self.indice(id) else { return };
                let t = t.trim().to_string();
                buscador::titular_visita(&self.pestanas[i].url, &t);
                self.pestanas[i].titulo = t;
                if i == self.activa {
                    self.mostrar_estado();
                }
            }
            Evento::Cargando(id, b) => {
                let Some(i) = self.indice(id) else { return };
                self.pestanas[i].cargando = b;
                if i == self.activa {
                    let _ = self.barra.evaluate_script(&format!("setLoading({b})"));
                }
            }
            Evento::Cargada(id, url) => {
                if let Some(i) = self.indice(id) {
                    buscador::registrar_visita(&url, &self.pestanas[i].titulo);
                }
                // La pestana que se estaba preparando oculta ya cargo: se ensena (pero nunca antes
                // de REVELAR_MIN desde que se creo: los primeros fotogramas del motor salen rotos).
                if let Some(r) = self.por_revelar.as_ref().filter(|r| r.id == id && r.por_carga) {
                    let turno = r.turno;
                    match REVELAR_MIN.checked_sub(r.creada.elapsed()) {
                        Some(falta) => self.revelar_en(id, turno, falta),
                        None => self.revelar(id, turno),
                    }
                }
            }
            Evento::Revelar(id, turno) => self.revelar(id, turno),
            Evento::Abrir(url) => {
                self.cerrar_vista();
                self.nueva_pestana(&url);
            }
            Evento::Externo(pedida) => {
                self.cerrar_vista();
                self.nueva_pestana(&resolver(&pedida));
                if self.ventana.is_minimized() {
                    self.ventana.set_minimized(false);
                }
                self.ventana.set_focus();
            }
            Evento::AltoBarra(lista) => {
                self.lista_barra = lista;
                self.colocar_barra();
            }
            Evento::Miniatura(id, datos) => {
                if let Some(jpeg) = datos {
                    let js = format!("miniatura({id}, 'data:image/jpeg;base64,{}')", motor::base64(&jpeg));
                    let _ = self.barra.evaluate_script(&js);
                }
                // La pestana que acabas de dejar ya tiene su miniatura: ahora se esconde y duerme.
                // Si la nueva aun se esta preparando, la vieja sigue a la vista hasta entonces.
                let tapando = self.por_revelar.as_ref().is_some_and(|r| r.anterior == Some(id));
                if let Some(i) = self.indice(id)
                    && i != self.activa && !tapando
                {
                    self.dormir(i);
                }
            }
            Evento::Atajo(a) => match a {
                Atajo::Barra => {
                    let _ = self.barra.focus();
                    let _ = self.barra.evaluate_script("focusUrl()");
                }
                Atajo::Nueva => {
                    self.cerrar_vista();
                    self.nueva_pestana(INICIO);
                }
                Atajo::Cerrar => self.cerrar_pestana(self.activa),
                Atajo::Pestanas => self.alternar_vista(),
                Atajo::Privada => self.abrir_privada(),
                Atajo::Reabrir => self.reabrir(),
                Atajo::Ir(n) => {
                    let total = self.pestanas.len();
                    // Alt+9 siempre va a la ultima.
                    let i = if n == 9 { total - 1 } else { n - 1 };
                    if i < total {
                        if self.en_vista {
                            // Con la vista abierta (mantienes Alt): la tarjeta crece hasta la
                            // pagina, igual que al hacer clic en ella.
                            let id = self.pestanas[i].id;
                            let _ = self.barra.evaluate_script(&format!("entrarEn({id})"));
                        } else {
                            self.ir_a(i);
                        }
                    }
                }
                Atajo::Mover(paso) => {
                    let total = self.pestanas.len() as i32;
                    let i = (self.activa as i32 + paso).rem_euclid(total) as usize;
                    self.ir_a(i);
                }
                Atajo::MantenerAlt(n) => {
                    // Si entretanto se solto Alt o se pulso otra tecla, ya no vale.
                    if motor::alt_sigue(n) && !self.en_vista {
                        self.abrir_vista();
                        motor::vista_por_alt(true);
                    }
                }
                Atajo::Flecha(tecla) => {
                    if self.en_vista {
                        let _ = self.barra.evaluate_script(&format!("moverSel('{tecla}')"));
                    }
                }
                Atajo::SoltarAlt => {
                    if self.en_vista {
                        let _ = self.barra.evaluate_script("soltarAlt()");
                    }
                }
                Atajo::Detener => {
                    let p = &self.pestanas[self.activa];
                    if p.cargando
                        && let Some(vista) = p.vista.as_ref()
                    {
                        motor::detener(vista);
                    }
                }
            },
            Evento::Barra(msg) => self.mensaje_barra(&msg),
            Evento::Permiso(n, origen, tipo) => {
                let host = origen.split_once("://").map_or(origen.as_str(), |(_, h)| h);
                let js = format!(
                    "pedirPermiso({n}, {}, {})",
                    texto_js(host),
                    texto_js(privacidad::frase(&tipo))
                );
                let _ = self.barra.evaluate_script(&js);
            }
            Evento::Clave(url) => {
                if let Some(d) = privacidad::aprender(&url) {
                    let _ = self.barra.evaluate_script(&format!("avisoProtegido({})", texto_js(&d)));
                }
            }
            Evento::BorrarDatos { sitios, cache } => motor::borrar_datos(&self.barra, sitios, cache),
        }
    }

    fn mensaje_barra(&mut self, msg: &str) {
        match msg {
            "pestanas" => return self.alternar_vista(),
            "salir" => {
                self.cerrar_vista();
                self.enfocar_pagina();
                return;
            }
            "tema" => return self.cambiar_tema(),
            "privada" => return self.abrir_privada(),
            "nueva" => {
                // Con la vista abierta, la pestana se prepara detras; cuando esta lista, revelar()
                // le pide a la barra que haga crecer la tarjeta "Nueva pestana" (y luego llega "salir").
                return self.nueva_pestana(INICIO);
            }
            _ => {}
        }
        if let Some(id) = msg.strip_prefix("tab:").and_then(|v| v.parse().ok()) {
            if let Some(i) = self.indice(id) {
                // Primero la pestana se pone detras de la vista (que esta terminando de crecer
                // la miniatura) y luego se quita la vista: la pagina aparece justo en su sitio.
                self.activar(i);
                // Si estaba descartada y su motor esta arrancando, la miniatura grande se queda
                // tapando hasta que este lista (revelar() quita la vista entonces).
                if let Some(r) = self.por_revelar.as_mut().filter(|r| r.id == id) {
                    r.cerrar_vista = true;
                    return;
                }
                self.cerrar_vista();
                self.enfocar_pagina();
            }
            return;
        }
        if let Some(resto) = msg.strip_prefix("permiso:") {
            // "permiso:N:si" / "permiso:N:no" (se recuerda) / "permiso:N:cerrar" (no se recuerda)
            let (n, respuesta) = resto.split_once(':').unwrap_or((resto, ""));
            let Ok(n) = n.parse::<u64>() else { return };
            let decision = match respuesta {
                "si" => Some(true),
                "no" => Some(false),
                _ => None,
            };
            if let Some((origen, tipo)) = motor::responder_permiso(n, decision.unwrap_or(false))
                && let Some(permitir) = decision
            {
                privacidad::guardar_permiso(&origen, &tipo, permitir);
            }
            return;
        }
        if let Some(id) = msg.strip_prefix("cerrar:").and_then(|v| v.parse().ok()) {
            if let Some(i) = self.indice(id) {
                self.cerrar_pestana(i);
            }
            return;
        }

        // Acciones sobre la pestana que estas viendo.
        self.cerrar_vista();
        let Some(vista) = self.pestanas[self.activa].vista.as_ref() else { return };
        match msg {
            "back" => { let _ = vista.evaluate_script("history.back()"); }
            "forward" => { let _ = vista.evaluate_script("history.forward()"); }
            "reload" => { let _ = vista.reload(); }
            "stop" => motor::detener(vista),
            "home" => { let _ = vista.load_url(INICIO); }
            m if m.starts_with("go:") => { let _ = vista.load_url(&resolver(&m[3..])); }
            _ => {}
        }
        let _ = vista.focus();
    }

    fn indice(&self, id: u32) -> Option<usize> {
        self.pestanas.iter().position(|p| p.id == id)
    }

    /// Crea el WebView de una pestana (al abrirla o al despertar una descartada).
    /// `oculta`: se crea sin ensenar (ver PorRevelar).
    fn crear_vista(&mut self, id: u32, url: &str, oculta: bool) -> WebView {
        let (_, rect) = medidas(&self.ventana);
        let fondo = if self.oscuro() { (27, 27, 29, 255) } else { (255, 255, 255, 255) };
        let (p1, p2, p3, p4) = (self.proxy.clone(), self.proxy.clone(), self.proxy.clone(), self.proxy.clone());
        let p5 = self.proxy.clone();
        let vista = WebViewBuilder::new_with_web_context(&mut self.contexto)
            .with_additional_browser_args(self.args_motor.as_str())
            .with_bounds(rect)
            .with_background_color(fondo)
            .with_asynchronous_custom_protocol("berners".into(), |_id, req, resp| buscador::servir(req, resp))
            .with_url(url)
            .with_incognito(self.privada)
            .with_initialization_script(JS_CLAVE)
            .with_ipc_handler(move |req: Request<String>| {
                // La direccion la pone el motor (no la pagina): no se puede falsificar.
                if req.body() == "clave" {
                    let _ = p5.send_event(Evento::Clave(req.uri().to_string()));
                }
            })
            .with_visible(!oculta)
            .with_focused(!oculta)
            .with_on_page_load_handler(move |ev, url| {
                let cargando = matches!(ev, PageLoadEvent::Started);
                let _ = p1.send_event(Evento::Cargando(id, cargando));
                if !cargando {
                    let _ = p1.send_event(Evento::Cargada(id, url.clone()));
                }
                let _ = p1.send_event(Evento::Url(id, url));
            })
            .with_document_title_changed_handler(move |t| {
                let _ = p2.send_event(Evento::Titulo(id, t));
            })
            .with_new_window_req_handler(move |url, ventana| {
                // Una ventanita con tamano (window.open con width/height) es casi siempre un
                // inicio de sesion ("Continuar con Google"...): se abre como ventana aparte
                // para que pueda devolver el resultado a la pagina. Los enlaces normales
                // que piden ventana nueva se abren en otra pestana.
                if ventana.size.is_some() {
                    return NewWindowResponse::Allow;
                }
                let _ = p3.send_event(Evento::Abrir(url));
                NewWindowResponse::Deny
            })
            .build_as_child(&self.ventana)
            .expect("no se pudo crear la pestana");
        let _ = bloqueador::instalar(&vista);
        motor::al_empezar(&vista, id, self.proxy.clone());
        motor::esquema(&vista, self.tema);
        motor::permisos(&vista, self.proxy.clone());
        motor::atajos(&vista, p4);
        vista
    }

    fn nueva_pestana(&mut self, url: &str) {
        let id = self.siguiente_id;
        self.siguiente_id += 1;
        // Sin motor todavia: activar() lo crea (oculto si hay algo a la vista que tape).
        self.pestanas.push(Pestana {
            id,
            vista: None,
            url: url.to_string(),
            titulo: String::new(),
            cargando: true,
            oculta_desde: None,
        });
        let i = self.pestanas.len() - 1;
        self.activar(i);
    }

    /// Pasa a ver la pestana i. La anterior se queda debajo hasta tener su miniatura y luego duerme.
    fn activar(&mut self, i: usize) {
        let anterior = self.activa;
        self.activa = i;
        // Si otra pestana se estaba preparando, ya no se va a ver: se queda oculta y la que
        // tapaba vuelve a su sitio normal (dormir si no es la activa).
        let mut a_medias = None;
        if let Some(r) = self.por_revelar.take() {
            a_medias = Some(r.id);
            if let Some(j) = r.anterior.and_then(|a| self.indice(a))
                && j != i
            {
                self.dormir(j);
            }
        }

        // La que se estaba viendo (si sigue a la vista, tapa mientras la nueva se prepara).
        let mut anterior_visible = None;
        if anterior != i
            && let Some(vista) = self.pestanas.get(anterior).and_then(|p| p.vista.as_ref())
        {
            let id = self.pestanas[anterior].id;
            if self.pestanas[anterior].oculta_desde.is_none() && a_medias != Some(id) {
                anterior_visible = Some(id);
            }
            let proxy = self.proxy.clone();
            motor::capturar(vista, move |datos| {
                let _ = proxy.send_event(Evento::Miniatura(id, datos));
            });
        }

        let id = self.pestanas[i].id;
        // Hay algo a la vista que puede tapar mientras esta se prepara: la vista de pestanas
        // o la pagina anterior.
        let hay_tapa = self.en_vista || anterior_visible.is_some() || self.tapa_cerrada.is_some();
        // Estaba dormida (escondida y con poca memoria): al ensenarla, el motor tarda un
        // instante en repintarla y se veia un fotograma viejo o en blanco.
        let dormida = self.pestanas[i].vista.is_some() && self.pestanas[i].oculta_desde.is_some();

        let mut despertando = false;
        if self.pestanas[i].vista.is_none() {
            // Nueva o descartada: su motor arranca ahora. Se prepara oculta y se ensena cuando cargue.
            let url = self.pestanas[i].url.clone();
            let vista = self.crear_vista(id, &url, hay_tapa);
            self.pestanas[i].vista = Some(vista);
            if hay_tapa {
                self.turno_revelar += 1;
                self.por_revelar = Some(PorRevelar {
                    id,
                    turno: self.turno_revelar,
                    anterior: anterior_visible,
                    creada: Instant::now(),
                    cerrar_vista: false,
                    por_carga: true,
                });
                self.revelar_en(id, self.turno_revelar, REVELAR_MAX);
            }
        } else if dormida && hay_tapa {
            // Se pone visible DETRAS de lo que ya se ve, se le pide una captura (eso obliga al
            // motor a pintarla) y al terminar se trae delante (Evento::Revelar).
            despertando = true;
            self.turno_revelar += 1;
            self.por_revelar = Some(PorRevelar {
                id,
                turno: self.turno_revelar,
                anterior: anterior_visible,
                creada: Instant::now(),
                cerrar_vista: false,
                por_carga: false,
            });
            self.revelar_en(id, self.turno_revelar, REVELAR_DESPERTAR);
        }

        let creando = self.por_revelar.as_ref().is_some_and(|r| r.id == id && r.por_carga);
        // Ventana bajo la que se coloca mientras se prepara: la vista de pestanas o la anterior.
        let tapa = if self.en_vista {
            Some(self.barra.hwnd())
        } else {
            anterior_visible
                .and_then(|a| self.indice(a))
                .and_then(|j| self.pestanas[j].vista.as_ref())
                .or(self.tapa_cerrada.as_ref())
                .map(|v| v.hwnd())
        };
        let (_, rect) = medidas(&self.ventana);
        let proxy = self.proxy.clone();
        let turno = self.turno_revelar;
        let p = &mut self.pestanas[i];
        p.oculta_desde = None;
        if let Some(vista) = p.vista.as_ref() {
            let _ = vista.set_bounds(rect);
            let _ = vista.set_memory_usage_level(MemoryUsageLevel::Normal);
            if creando {
                // Sigue oculta hasta que cargue (revelar la ensena).
                if let Some(t) = tapa {
                    motor::poner_debajo(vista.hwnd(), t);
                }
            } else if despertando {
                if let Some(t) = tapa {
                    motor::poner_debajo(vista.hwnd(), t);
                }
                let _ = vista.set_visible(true);
                motor::capturar(vista, move |datos| {
                    let _ = proxy.send_event(Evento::Miniatura(id, datos));
                    let _ = proxy.send_event(Evento::Revelar(id, turno));
                });
            } else if self.en_vista {
                // Con la vista de pestanas abierta, la pagina va DETRAS de ella:
                // asi no aparece de golpe por encima (el "flash" al cerrar una pestana).
                motor::poner_debajo(vista.hwnd(), self.barra.hwnd());
                let _ = vista.set_visible(true);
            } else {
                let _ = vista.set_visible(true);
                motor::traer_al_frente(vista.hwnd());
                let _ = vista.focus();
            }
        }
        // Si ya se ve sin esperar, la pestana cerrada que tapaba sobra.
        if self.por_revelar.is_none() {
            self.tapa_cerrada = None;
        }
        self.colocar_barra();
        self.mostrar_estado();
    }

    /// Pide ensenar la pestana `id` dentro de `espera` (si para entonces sigue preparandose).
    fn revelar_en(&self, id: u32, turno: u64, espera: Duration) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(espera);
            let _ = proxy.send_event(Evento::Revelar(id, turno));
        });
    }

    /// La pestana que se preparaba oculta ya esta lista: se ensena en su sitio.
    fn revelar(&mut self, id: u32, turno: u64) {
        let Some(r) = self.por_revelar.take_if(|r| r.id == id && r.turno == turno) else { return };
        // La pestana cerrada que tapaba se suelta al salir de aqui (ya con la nueva delante).
        let _tapa = self.tapa_cerrada.take();
        let Some(i) = self.indice(id).filter(|&i| i == self.activa) else { return };
        let Some(vista) = self.pestanas[i].vista.as_ref() else { return };
        if self.en_vista {
            motor::poner_debajo(vista.hwnd(), self.barra.hwnd());
            let _ = vista.set_visible(true);
            if r.cerrar_vista {
                // Elegida en la vista: la miniatura grande tapaba; ya se puede quitar.
                self.cerrar_vista();
                self.enfocar_pagina();
            } else {
                // "Nueva pestana": ahora crece la tarjeta (la barra avisa con "salir").
                let _ = self.barra.evaluate_script("nuevaLista()");
            }
        } else {
            let _ = vista.set_visible(true);
            motor::traer_al_frente(vista.hwnd());
            let _ = vista.focus();
        }
        // La que tapaba ya no hace falta: a dormir (o, si era la cerrada, fuera).
        if let Some(j) = r.anterior.and_then(|a| self.indice(a))
            && j != self.activa
        {
            self.dormir(j);
        }
    }

    /// Esconde una pestana que no estas mirando y le pide liberar memoria.
    fn dormir(&mut self, i: usize) {
        let p = &mut self.pestanas[i];
        if let Some(vista) = p.vista.as_ref() {
            let _ = vista.set_visible(false);
            let _ = vista.set_memory_usage_level(MemoryUsageLevel::Low);
        }
        if p.oculta_desde.is_none() {
            p.oculta_desde = Some(Instant::now());
        }
    }

    fn cerrar_pestana(&mut self, i: usize) {
        if i >= self.pestanas.len() {
            return;
        }
        let mut cerrada = self.pestanas.remove(i); // al soltar el WebView se libera su memoria
        // Si era la que se veia, se queda un instante tapando (callada) mientras la siguiente
        // se prepara: asi no aparece de golpe ni con un fotograma viejo.
        // (Solo si de verdad se veia: una que aun se preparaba oculta no tapa nada.)
        let preparandose = self.por_revelar.as_ref().is_some_and(|r| r.id == cerrada.id);
        if i == self.activa && !self.en_vista && !preparandose
            && let Some(vista) = cerrada.vista.take()
        {
            motor::silenciar(&vista);
            self.tapa_cerrada = Some(vista);
        }
        // Se recuerda para Ctrl+Shift+T (la portada vacia no hace falta recuperarla).
        if cerrada.url != INICIO {
            self.cerradas.push((cerrada.url, cerrada.titulo));
            if self.cerradas.len() > MAX_CERRADAS {
                self.cerradas.remove(0);
            }
        }
        if self.pestanas.is_empty() {
            self.activa = 0;
            self.nueva_pestana(INICIO);
        } else if i == self.activa {
            // Se pasa a la de al lado (sin capturar la que ya no existe).
            self.activa = usize::MAX;
            self.activar(i.min(self.pestanas.len() - 1));
        } else if i < self.activa {
            self.activa -= 1;
        }
        self.mostrar_estado();
        if self.en_vista {
            self.enviar_vista();
        }
    }

    /// Ctrl+Shift+T: vuelve a abrir la ultima pestana cerrada.
    fn reabrir(&mut self) {
        let Some((url, titulo)) = self.cerradas.pop() else { return };
        self.cerrar_vista();
        self.nueva_pestana(&url);
        // El titulo se ve enseguida en la barra, antes de que la pagina termine de cargar.
        let i = self.pestanas.len() - 1;
        self.pestanas[i].titulo = titulo;
        self.mostrar_estado();
    }

    /// Salta a la pestana i desde el teclado (cierra la vista de pestanas si estaba abierta).
    fn ir_a(&mut self, i: usize) {
        self.cerrar_vista();
        if i != self.activa {
            self.activar(i);
        }
        self.enfocar_pagina();
    }

    /// Cada minuto: las pestanas que llevan mucho sin mirarse se descartan (salvo si suenan).
    fn repasar(&mut self) {
        self.ultimo_repaso = Instant::now();
        for (i, p) in self.pestanas.iter_mut().enumerate() {
            if i == self.activa {
                continue;
            }
            let vieja = p.oculta_desde.is_some_and(|t| t.elapsed() >= DESCARTAR_TRAS);
            if vieja && p.vista.as_ref().is_some_and(|v| !motor::suena(v)) {
                p.vista = None;
            }
        }
    }

    fn alternar_vista(&mut self) {
        if self.en_vista {
            // La barra hace crecer la miniatura de la pestana actual y luego avisa con "salir".
            let _ = self.barra.evaluate_script("volver()");
        } else {
            self.abrir_vista();
        }
    }

    fn abrir_vista(&mut self) {
        // Miniatura fresca de la pestana actual.
        if let Some(vista) = self.pestanas[self.activa].vista.as_ref() {
            let id = self.pestanas[self.activa].id;
            let proxy = self.proxy.clone();
            motor::capturar(vista, move |datos| {
                let _ = proxy.send_event(Evento::Miniatura(id, datos));
            });
        }
        self.en_vista = true;
        self.poner_titulo();
        self.enviar_vista();
        self.colocar_barra();
        let _ = self.barra.focus();
    }

    fn cerrar_vista(&mut self) {
        if !self.en_vista {
            return;
        }
        self.en_vista = false;
        motor::vista_por_alt(false);
        self.poner_titulo();
        let _ = self.barra.evaluate_script("ocultarPestanas()");
        self.colocar_barra();
    }

    fn enviar_vista(&self) {
        let lista: Vec<serde_json::Value> = self
            .pestanas
            .iter()
            .enumerate()
            .map(|(i, p)| {
                serde_json::json!({
                    "id": p.id,
                    "titulo": titulo_visible(p),
                    "url": if p.url.starts_with(INICIO) { "" } else { p.url.as_str() },
                    "activa": i == self.activa,
                })
            })
            .collect();
        let _ = self
            .barra
            .evaluate_script(&format!("mostrarPestanas({})", serde_json::Value::from(lista)));
    }

    fn enfocar_pagina(&self) {
        if let Some(vista) = self.pestanas.get(self.activa).and_then(|p| p.vista.as_ref()) {
            let _ = vista.focus();
        }
    }

    /// Barra de direcciones, titulo de la ventana y contador segun la pestana actual.
    fn mostrar_estado(&self) {
        let Some(p) = self.pestanas.get(self.activa) else { return };
        let mostrar = match p.url.strip_prefix(INICIO) {
            // En los resultados de Berners la barra muestra lo que buscaste.
            Some(resto) if resto.starts_with("buscar?") => resto["buscar?".len()..]
                .split('&')
                .find_map(|v| v.strip_prefix("q="))
                .map(decodificar)
                .unwrap_or_default(),
            Some(_) => String::new(),
            None => p.url.clone(),
        };
        let _ = self.barra.evaluate_script(&format!(
            "setUrl({});setLoading({});setPestanas({})",
            texto_js(&mostrar),
            p.cargando,
            self.pestanas.len()
        ));
        self.poner_titulo();
    }

    /// Titulo de la ventana: el de la pagina activa, o solo "Berners" con la vista de pestanas abierta.
    fn poner_titulo(&self) {
        let Some(p) = self.pestanas.get(self.activa) else { return };
        let t = titulo_visible(p);
        let nombre = if self.privada { "Berners privada" } else { "Berners" };
        if self.en_vista || t == "Berners" {
            self.ventana.set_title(nombre);
        } else {
            self.ventana.set_title(&format!("{t} | {nombre}"));
        }
    }

    fn redimensionar(&mut self, minimizada: bool) {
        if minimizada != self.minimizada {
            self.minimizada = minimizada;
            let nivel = if minimizada { MemoryUsageLevel::Low } else { MemoryUsageLevel::Normal };
            let _ = self.barra.set_memory_usage_level(nivel);
            if let Some(vista) = self.pestanas[self.activa].vista.as_ref() {
                let _ = vista.set_memory_usage_level(nivel);
            }
        }
        if !self.minimizada {
            let (_, rect) = medidas(&self.ventana);
            for vista in self.pestanas.iter().filter_map(|p| p.vista.as_ref()) {
                let _ = vista.set_bounds(rect);
            }
            self.colocar_barra();
        }
    }

    /// Coloca la barra. Con sugerencias abiertas crece hacia abajo por encima de la pagina,
    /// recortada con la forma de la lista. En la vista de pestanas ocupa toda la ventana.
    fn colocar_barra(&self) {
        use windows::Win32::Graphics::Gdi::{
            CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, HGDIOBJ, RGN_OR, SetWindowRgn,
        };
        let (mut rect, _) = medidas(&self.ventana);
        let hwnd = self.barra.hwnd();
        let escala = self.ventana.scale_factor();
        let tam = self.ventana.inner_size().to_logical::<f64>(escala);

        if self.en_vista {
            unsafe {
                SetWindowRgn(hwnd, None, true);
            }
            rect.size = LogicalSize::new(tam.width, tam.height).into();
            let _ = self.barra.set_bounds(rect);
            motor::traer_al_frente(hwnd);
            return;
        }

        let lista = self.lista_barra;
        if lista.fondo <= ALTO_BARRA {
            unsafe {
                SetWindowRgn(hwnd, None, true);
            }
            let _ = self.barra.set_bounds(rect);
            return;
        }

        let fondo = lista.fondo.min(tam.height);
        rect.size = LogicalSize::new(tam.width, fondo).into();
        // Forma visible = la fila de la barra + la lista (con las esquinas de abajo redondeadas).
        let px = |v: f64| (v * escala).round() as i32;
        unsafe {
            let fila = CreateRectRgn(0, 0, px(tam.width), px(ALTO_BARRA));
            let radio = px(30.0);
            let caja = CreateRoundRectRgn(
                px(lista.izquierda),
                0,
                px(lista.izquierda + lista.ancho) + 1,
                px(fondo) + 1,
                radio,
                radio,
            );
            CombineRgn(Some(fila), Some(fila), Some(caja), RGN_OR);
            let _ = DeleteObject(HGDIOBJ(caja.0));
            // Windows se queda con la region "fila": no hay que borrarla.
            SetWindowRgn(hwnd, Some(fila), true);
        }
        let _ = self.barra.set_bounds(rect);
        motor::traer_al_frente(hwnd);
    }
}

/// Nombre de una pestana para mostrarlo (titulo, o la direccion si aun no tiene).
fn archivo_tema() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("Berners").join("tema.txt"))
}

fn leer_tema() -> Option<bool> {
    match std::fs::read_to_string(archivo_tema()?).ok()?.trim() {
        "oscuro" => Some(true),
        "claro" => Some(false),
        _ => None,
    }
}

fn titulo_visible(p: &Pestana) -> String {
    let t = p.titulo.trim();
    if p.url.starts_with(INICIO) && (t.is_empty() || t == "Berners" || t.starts_with(INICIO)) {
        return "Berners".into();
    }
    if !t.is_empty() {
        return t.to_string();
    }
    let sin_esquema = p.url.split_once("://").map(|(_, r)| r).unwrap_or(&p.url);
    sin_esquema.split(['/', '?', '#']).next().unwrap_or("Nueva pestaña").to_string()
}

/// Posicion de la barra y de la pagina dentro de la ventana.
fn medidas(ventana: &Window) -> (Rect, Rect) {
    let tam = ventana.inner_size().to_logical::<f64>(ventana.scale_factor());
    let barra = Rect {
        position: LogicalPosition::new(0.0, 0.0).into(),
        size: LogicalSize::new(tam.width, ALTO_BARRA).into(),
    };
    let pagina = Rect {
        position: LogicalPosition::new(0.0, ALTO_BARRA).into(),
        size: LogicalSize::new(tam.width, (tam.height - ALTO_BARRA).max(0.0)).into(),
    };
    (barra, pagina)
}

mod motor {
    //! Funciones de WebView2 que wry no trae: atajos de teclado, miniaturas y audio.
    use super::{Atajo, Evento, privacidad};
    use std::{
        cell::RefCell,
        collections::HashMap,
        rc::Rc,
        sync::atomic::{AtomicBool, AtomicU64, Ordering},
    };
    use tao::event_loop::EventLoopProxy;
    use webview2_com::{
        AcceleratorKeyPressedEventHandler, CapturePreviewCompletedHandler, ClearBrowsingDataCompletedHandler,
        NavigationStartingEventHandler, PermissionRequestedEventHandler, SourceChangedEventHandler, take_pwstr,
        Microsoft::Web::WebView2::Win32::*,
    };
    use windows::Win32::{
        Foundation::{HGLOBAL, HWND},
        System::Com::{IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET, StructuredStorage::CreateStreamOnHGlobal},
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT},
            WindowsAndMessaging::{HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos},
        },
    };
    use windows::core::{BOOL, Interface, PWSTR};
    use wry::{WebView, WebViewExtWindows};

    // Estado de Alt, compartido por todas las vistas: al abrirse la vista de pestanas el foco
    // pasa a la barra, asi que Alt se pulsa en una pagina y se suelta en otra.
    /// Cuenta las pulsaciones de Alt; cualquier otra tecla o soltar Alt la cambia (cancela la espera).
    static PULSACION_ALT: AtomicU64 = AtomicU64::new(0);
    /// Alt esta pulsado sin ninguna otra tecla.
    static SOLO_ALT: AtomicBool = AtomicBool::new(false);
    /// La vista de pestanas la abrio mantener Alt: al soltarlo se entra en la elegida.
    static POR_ALT: AtomicBool = AtomicBool::new(false);

    /// Sigue siendo la misma pulsacion de Alt (no se solto ni se pulso otra tecla).
    pub fn alt_sigue(n: u64) -> bool {
        PULSACION_ALT.load(Ordering::SeqCst) == n && SOLO_ALT.load(Ordering::SeqCst)
    }

    pub fn vista_por_alt(si: bool) {
        POR_ALT.store(si, Ordering::SeqCst);
    }

    /// Atajos de teclado: Ctrl+L, Ctrl+T, Ctrl+W, Ctrl+Tab, Ctrl+Shift+T, Alt+1..9,
    /// Ctrl+AvPag/RePag, Esc y mantener Alt. Los atiende el motor, asi ninguna web puede imitarlos.
    pub fn atajos(wv: &WebView, proxy: EventLoopProxy<Evento>) {
        let mut token = 0i64;
        let manejador = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut tipo = COREWEBVIEW2_KEY_EVENT_KIND::default();
            unsafe { args.KeyEventKind(&mut tipo)? };
            let mut tecla = 0u32;
            unsafe { args.VirtualKey(&mut tecla)? };
            let baja = tipo == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN || tipo == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN;
            let sube = tipo == COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP || tipo == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_UP;

            // Alt (VK_MENU). AltGr manda Ctrl+Alt: ese no cuenta (sirve para escribir @, #...).
            if tecla == 0x12 {
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                if baja {
                    let mut estado = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                    unsafe { args.PhysicalKeyStatus(&mut estado)? };
                    if !estado.WasKeyDown.as_bool() && !ctrl {
                        // Al pulsar Alt sale la vista de pestanas al momento.
                        let n = PULSACION_ALT.fetch_add(1, Ordering::SeqCst) + 1;
                        SOLO_ALT.store(true, Ordering::SeqCst);
                        unsafe { args.SetHandled(true)? };
                        let _ = proxy.send_event(Evento::Atajo(Atajo::MantenerAlt(n)));
                    }
                } else if sube {
                    PULSACION_ALT.fetch_add(1, Ordering::SeqCst);
                    let solo = SOLO_ALT.swap(false, Ordering::SeqCst);
                    if POR_ALT.swap(false, Ordering::SeqCst) {
                        unsafe { args.SetHandled(true)? };
                        let _ = proxy.send_event(Evento::Atajo(Atajo::SoltarAlt));
                    } else if solo {
                        // Sin esto Windows activaria el menu de la ventana (y la siguiente tecla se perderia).
                        unsafe { args.SetHandled(true)? };
                    }
                }
                return Ok(());
            }
            if baja {
                // Alt+1..8 va a esa pestana y Alt+9 a la ultima (AltGr, que es Ctrl+Alt, no cuenta).
                let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                if alt && !ctrl && (0x31..=0x39).contains(&tecla) {
                    SOLO_ALT.store(false, Ordering::SeqCst);
                    PULSACION_ALT.fetch_add(1, Ordering::SeqCst);
                    unsafe { args.SetHandled(true)? };
                    let _ = proxy.send_event(Evento::Atajo(Atajo::Ir((tecla - 0x30) as usize)));
                    return Ok(());
                }
                // Con la vista abierta por Alt, las flechas eligen pestana (y no van atras/adelante).
                if POR_ALT.load(Ordering::SeqCst) {
                    let flecha = match tecla {
                        0x25 => Some("ArrowLeft"),
                        0x26 => Some("ArrowUp"),
                        0x27 => Some("ArrowRight"),
                        0x28 => Some("ArrowDown"),
                        _ => None,
                    };
                    if let Some(f) = flecha {
                        unsafe { args.SetHandled(true)? };
                        let _ = proxy.send_event(Evento::Atajo(Atajo::Flecha(f)));
                        return Ok(());
                    }
                }
                // Otra tecla con Alt (Alt+flecha = atras/adelante...): ya no es "mantener Alt".
                SOLO_ALT.store(false, Ordering::SeqCst);
                PULSACION_ALT.fetch_add(1, Ordering::SeqCst);
            }
            if tipo != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                return Ok(());
            }
            if unsafe { GetKeyState(VK_CONTROL.0 as i32) } >= 0 {
                // Esc para la carga, pero la pagina tambien lo recibe (para cerrar sus menus).
                if tecla == 0x1B {
                    let _ = proxy.send_event(Evento::Atajo(Atajo::Detener));
                }
                return Ok(());
            }
            let mayus = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            let atajo = match tecla {
                0x4E if mayus => Atajo::Privada, // Shift+N
                0x54 if mayus => Atajo::Reabrir, // Shift+T
                0x4C => Atajo::Barra,    // L
                0x54 => Atajo::Nueva,    // T
                0x57 => Atajo::Cerrar,   // W
                0x09 => Atajo::Pestanas, // Tab
                0x22 => Atajo::Mover(1),  // AvPag
                0x21 => Atajo::Mover(-1), // RePag
                _ => return Ok(()),
            };
            unsafe { args.SetHandled(true)? };
            let _ = proxy.send_event(Evento::Atajo(atajo));
            Ok(())
        }));
        unsafe {
            let _ = wv.controller().add_AcceleratorKeyPressed(&manejador, &mut token);
        }
    }

    /// Avisa en cuanto la pagina empieza a abrirse (antes de que el servidor conteste),
    /// para que la linea de carga salga desde el primer momento.
    pub fn al_empezar(wv: &WebView, id: u32, proxy: EventLoopProxy<Evento>) {
        let mut token = 0i64;
        let p = proxy.clone();
        let manejador = NavigationStartingEventHandler::create(Box::new(move |_, _| {
            let _ = p.send_event(Evento::Cargando(id, true));
            Ok(())
        }));
        // Las webs que cambian de pagina sin recargar (YouTube, Instagram, X...) solo avisan
        // por aqui: sin esto la barra y las pestanas guardadas se quedarian con la direccion vieja.
        let cambio = SourceChangedEventHandler::create(Box::new(move |wv, _| {
            let Some(wv) = wv else { return Ok(()) };
            let mut uri = PWSTR::null();
            unsafe { wv.Source(&mut uri)? };
            let _ = proxy.send_event(Evento::Url(id, take_pwstr(uri)));
            Ok(())
        }));
        unsafe {
            let _ = wv.webview().add_NavigationStarting(&manejador, &mut token);
            let _ = wv.webview().add_SourceChanged(&cambio, &mut token);
        }
    }

    /// Nombre propio para cada carpeta de datos (FNV-1a).
    fn marca() -> String {
        let datos = std::env::var("LOCALAPPDATA").unwrap_or_default().to_lowercase();
        let h = datos.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
        format!("Berners-{h:016x}")
    }

    fn nombre_tuberia() -> String {
        format!(r"\\.\pipe\{}", marca())
    }

    /// La ventana principal escucha aqui lo que le mandan las que se abren despues.
    pub fn escuchar_otras(proxy: EventLoopProxy<Evento>) {
        use std::{io::Read, os::windows::io::FromRawHandle};
        use windows::Win32::{
            Storage::FileSystem::PIPE_ACCESS_INBOUND,
            System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT},
        };
        let nombre = windows::core::HSTRING::from(nombre_tuberia());
        std::thread::spawn(move || loop {
            let tubo = unsafe {
                CreateNamedPipeW(
                    &nombre,
                    PIPE_ACCESS_INBOUND,
                    PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    0,
                    4096,
                    0,
                    None,
                )
            };
            if tubo.is_invalid() {
                return;
            }
            // Si la otra ya se conecto antes de llegar aqui, devuelve error pero sirve igual.
            let _ = unsafe { ConnectNamedPipe(tubo, None) };
            let mut archivo = unsafe { std::fs::File::from_raw_handle(tubo.0) };
            let mut texto = String::new();
            let leido = (&mut archivo).take(8192).read_to_string(&mut texto);
            drop(archivo);
            if leido.is_ok() && proxy.send_event(Evento::Externo(texto)).is_err() {
                return;
            }
        });
    }

    /// Manda lo pedido a la ventana de Berners que ya esta abierta. false si no contesta.
    pub fn enviar_a_la_abierta(pedida: &str) -> bool {
        use std::io::Write;
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        let ruta = nombre_tuberia();
        // La principal puede estar atendiendo a otra: se reintenta un momento.
        for _ in 0..20 {
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(&ruta) {
                // Deja que la otra ventana se ponga delante (Windows solo se lo permite
                // al programa que abriste tu).
                let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
                return f.write_all(pedida.as_bytes()).is_ok();
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    }

    /// true si es la primera ventana normal de Berners abierta con estos datos.
    pub fn primera_ventana() -> bool {
        use windows::Win32::{
            Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
            System::Threading::CreateMutexW,
        };
        let nombre = windows::core::HSTRING::from(format!("Local\\{}", marca()));
        unsafe {
            match CreateMutexW(None, false, &nombre) {
                // El mutex no se cierra: vive mientras viva Berners.
                Ok(_) => GetLastError() != ERROR_ALREADY_EXISTS,
                Err(_) => true,
            }
        }
    }

    /// Claro, oscuro o el de Windows (None) para todas las paginas del perfil.
    pub fn esquema(wv: &WebView, oscuro: Option<bool>) {
        let valor = match oscuro {
            None => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
            Some(true) => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
            Some(false) => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
        };
        unsafe {
            if let Ok(perfil) = wv.webview().cast::<ICoreWebView2_13>().and_then(|c| c.Profile()) {
                let _ = perfil.SetPreferredColorScheme(valor);
            }
        }
    }

    thread_local! {
        /// Permisos esperando a que respondas en la barra: numero -> (peticion, espera, origen, permiso).
        static PENDIENTES: RefCell<HashMap<u64, (ICoreWebView2PermissionRequestedEventArgs, ICoreWebView2Deferral, String, String)>> =
            RefCell::new(HashMap::new());
        static SIGUIENTE: RefCell<u64> = const { RefCell::new(1) };
    }

    fn tipo_permiso(k: COREWEBVIEW2_PERMISSION_KIND) -> Option<&'static str> {
        Some(match k {
            COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => "microfono",
            COREWEBVIEW2_PERMISSION_KIND_CAMERA => "camara",
            COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => "ubicacion",
            COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => "notificaciones",
            COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => "portapapeles",
            COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS => "descargas",
            COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE => "archivos",
            COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS => "sensores",
            COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS => "fuentes",
            COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES => "midi",
            COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT => "ventanas",
            // La reproduccion automatica y lo desconocido los decide el motor.
            _ => return None,
        })
    }

    /// Cuando una web pide camara, microfono, ubicacion...: si ya lo decidiste, se aplica;
    /// si no, la peticion espera y la barra te pregunta.
    pub fn permisos(wv: &WebView, proxy: EventLoopProxy<Evento>) {
        let mut token = 0i64;
        let manejador = PermissionRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut k = COREWEBVIEW2_PERMISSION_KIND::default();
            unsafe { args.PermissionKind(&mut k)? };
            let Some(tipo) = tipo_permiso(k) else { return Ok(()) };
            let mut uri = PWSTR::null();
            unsafe { args.Uri(&mut uri)? };
            let origen = privacidad::origen(&take_pwstr(uri));
            unsafe {
                // La decision la guarda Berners, no el motor.
                if let Ok(a3) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                    let _ = a3.SetSavesInProfile(false);
                }
                // Tambien vale para los marcos de dentro de la pagina (videollamadas incrustadas).
                if let Ok(a2) = args.cast::<ICoreWebView2PermissionRequestedEventArgs2>() {
                    let _ = a2.SetHandled(true);
                }
            }
            if let Some(permitir) = privacidad::permiso(&origen, tipo) {
                let estado = if permitir { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY };
                unsafe { args.SetState(estado)? };
                return Ok(());
            }
            let espera = unsafe { args.GetDeferral()? };
            let n = SIGUIENTE.with(|s| {
                let mut s = s.borrow_mut();
                *s += 1;
                *s
            });
            PENDIENTES.with(|p| p.borrow_mut().insert(n, (args, espera, origen.clone(), tipo.to_string())));
            let _ = proxy.send_event(Evento::Permiso(n, origen, tipo.to_string()));
            Ok(())
        }));
        unsafe {
            let _ = wv.webview().add_PermissionRequested(&manejador, &mut token);
        }
    }

    /// Respuesta de la barra a un permiso pendiente. Devuelve (origen, permiso).
    pub fn responder_permiso(n: u64, permitir: bool) -> Option<(String, String)> {
        let (args, espera, origen, tipo) = PENDIENTES.with(|p| p.borrow_mut().remove(&n))?;
        let estado = if permitir { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY };
        unsafe {
            let _ = args.SetState(estado);
            let _ = espera.Complete();
        }
        Some((origen, tipo))
    }

    /// Borra del perfil las cookies y datos de sitios (cierra las sesiones) y/o la cache.
    pub fn borrar_datos(wv: &WebView, sitios: bool, cache: bool) {
        let mut tipos = COREWEBVIEW2_BROWSING_DATA_KINDS(0);
        if sitios {
            tipos.0 |= COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0
                | COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY.0
                | COREWEBVIEW2_BROWSING_DATA_KINDS_DOWNLOAD_HISTORY.0;
        }
        if cache {
            tipos.0 |= COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0;
        }
        if tipos.0 == 0 {
            return;
        }
        unsafe {
            if let Ok(perfil) = wv
                .webview()
                .cast::<ICoreWebView2_13>()
                .and_then(|c| c.Profile())
                .and_then(|p| p.cast::<ICoreWebView2Profile2>())
            {
                let _ = perfil.ClearBrowsingData(tipos, &ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))));
            }
        }
    }

    /// Detiene la carga de la pagina.
    pub fn detener(wv: &WebView) {
        unsafe {
            let _ = wv.webview().Stop();
        }
    }

    /// Lo que se hace con la foto cuando esta lista. Se guarda compartido y se llama una sola
    /// vez (lo saca el primero que llega: la foto o el error).
    type AlCapturar = Rc<RefCell<Option<Box<dyn FnOnce(Option<Vec<u8>>)>>>>;

    /// Hace una foto (JPEG) de la pagina para la vista de pestanas.
    pub fn capturar(wv: &WebView, listo: impl FnOnce(Option<Vec<u8>>) + 'static) {
        let listo: AlCapturar = Rc::new(RefCell::new(Some(Box::new(listo))));
        let avisar = {
            let listo = listo.clone();
            move |datos| {
                if let Some(f) = listo.borrow_mut().take() {
                    f(datos);
                }
            }
        };
        let resultado = unsafe {
            CreateStreamOnHGlobal(HGLOBAL::default(), true).and_then(|stream| {
                let s = stream.clone();
                let avisar = avisar.clone();
                wv.webview().CapturePreview(
                    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
                    &stream,
                    &CapturePreviewCompletedHandler::create(Box::new(move |r| {
                        avisar(if r.is_ok() { leer(&s) } else { None });
                        Ok(())
                    })),
                )
            })
        };
        if resultado.is_err() {
            avisar(None);
        }
    }

    fn leer(s: &IStream) -> Option<Vec<u8>> {
        unsafe {
            s.Seek(0, STREAM_SEEK_SET, None).ok()?;
            let mut info = STATSTG::default();
            s.Stat(&mut info, STATFLAG_NONAME).ok()?;
            let mut datos = vec![0u8; info.cbSize as usize];
            let mut leidos = 0u32;
            s.Read(datos.as_mut_ptr() as _, datos.len() as u32, Some(&mut leidos)).ok().ok()?;
            datos.truncate(leidos as usize);
            (!datos.is_empty()).then_some(datos)
        }
    }

    /// Si la pestana esta sonando (musica, video...) no se descarta.
    pub fn suena(wv: &WebView) -> bool {
        let mut valor = BOOL::default();
        wv.webview()
            .cast::<ICoreWebView2_8>()
            .ok()
            .and_then(|w| unsafe { w.IsDocumentPlayingAudio(&mut valor) }.ok())
            .map(|_| valor.as_bool())
            .unwrap_or(false)
    }

    /// Calla una pagina (la pestana cerrada que aun tapa un instante no debe seguir sonando).
    pub fn silenciar(wv: &WebView) {
        if let Ok(w) = wv.webview().cast::<ICoreWebView2_8>() {
            unsafe {
                let _ = w.SetIsMuted(true);
            }
        }
    }

    /// Pone una vista justo debajo de otra (sin pasar nunca por delante).
    pub fn poner_debajo(hwnd: HWND, encima: HWND) {
        unsafe {
            let _ = SetWindowPos(hwnd, Some(encima), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    /// Pone una vista por delante de las demas.
    pub fn traer_al_frente(hwnd: HWND) {
        unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    pub fn base64(datos: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(datos.len().div_ceil(3) * 4);
        for c in datos.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            out.push(T[(n >> 18) as usize & 63] as char);
            out.push(T[(n >> 12) as usize & 63] as char);
            out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
            out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
        }
        out
    }
}

/// Convierte lo que escribe el usuario en una direccion: o es una web, o es una busqueda.
fn resolver(entrada: &str) -> String {
    let t = entrada.trim();
    if t.is_empty() {
        return INICIO.to_string();
    }
    direccion(t).unwrap_or_else(|| format!("{INICIO}buscar?q={}", codificar(t)))
}

/// Si el texto parece una direccion web, la devuelve completa.
fn direccion(t: &str) -> Option<String> {
    let t = t.trim();
    let minus = t.to_ascii_lowercase();
    if ["http://", "https://", "file:///", "about:", "edge:"].iter().any(|s| minus.starts_with(s)) {
        return Some(t.to_string());
    }
    if t.contains(char::is_whitespace) {
        return None;
    }
    let host = minus.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())).map_or(host, |(h, _)| h);
    let partes: Vec<&str> = host.split('.').collect();
    let es_ip = partes.len() == 4 && partes.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.chars().all(|c| c.is_ascii_digit()));
    // Tu PC o tu red (router, servidor de pruebas): casi nunca tienen https.
    if host == "localhost" || es_ip {
        return Some(format!("http://{t}"));
    }
    // "3.14" o "2.5" son numeros, no webs.
    if host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    if !host.contains('.') || host.ends_with('.') || host.starts_with('.') {
        return None;
    }
    // "node.js" o "main.py" son nombres, no webs: la terminacion tiene que ser
    // un dominio de verdad. Con "www." o una ruta se acepta cualquiera.
    let tld = host.rsplit('.').next().unwrap_or("");
    let explicito = host.starts_with("www.") || minus.len() > host.len() && minus[host.len()..].starts_with('/');
    let conocido = TLD_CONOCIDOS.split(' ').any(|d| d == tld) || tld.starts_with("xn--");
    let ambiguo = TLD_AMBIGUOS.split(' ').any(|d| d == tld) && partes.len() == 2;
    let es_web = explicito && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        || conocido && !ambiguo;
    es_web.then(|| format!("https://{t}"))
}

const TLD_CONOCIDOS: &str = "ac ad ae af ag ai al am ao aq ar as at au aw ax az ba bb bd be bf bg bh bi bj bm bn bo br bs bt bw by bz ca cc cd cf cg ch ci ck cl cm cn co cr cu cv cw cx cy cz de dj dk dm do dz ec ee eg er es et eu fi fj fk fm fo fr ga gd ge gf gg gh gi gl gm gn gp gq gr gs gt gu gw gy hk hm hn hr ht hu id ie il im in io iq ir is it je jm jo jp ke kg kh ki km kn kp kr kw ky kz la lb lc li lk lr ls lt lu lv ly ma mc md me mg mh mk ml mm mn mo mp mq mr ms mt mu mv mw mx my mz na nc ne nf ng ni nl no np nr nu nz om pa pe pf pg ph pk pl pm pn pr ps pt pw py qa re ro rs ru rw sa sb sc sd se sg sh si sk sl sm sn so sr ss st su sv sx sy sz tc td tf tg th tj tk tl tm tn to tr tt tv tw tz ua ug uk us uy uz va vc ve vg vi vn vu wf ws ye yt za zm zw com net org edu gov mil int info biz name pro app dev xyz online site store tech shop blog cloud page link live news art club top vip work wiki fun space website digital agency design studio media email world today network group company solutions services academy center life global zone social games game mobi asia travel jobs museum aero coop cat lat moe icu lol rocks ninja guru tools software systems codes ltd inc llc gg chat bot run new google youtube amazon microsoft apple local lan home internal arpa";
const TLD_AMBIGUOS: &str = "py rs md sh";

fn codificar(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn decodificar(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let hex = |c: u8| (c as char).to_digit(16);
                match (hex(b[i + 1]), hex(b[i + 2])) {
                    (Some(a), Some(z)) => { out.push((a * 16 + z) as u8); i += 2; }
                    _ => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Texto seguro para meter dentro de JavaScript.
fn texto_js(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Icono de la ventana (barra de titulo, barra de tareas, Alt+Tab): la B del logo, en negro
/// sobre blanco. Son 64x64 pixeles RGBA sacados de logo.png (Windows lo reduce si hace falta).
fn icono() -> Option<Icon> {
    const N: u32 = 64;
    const RGBA: &[u8] = include_bytes!("../assets/icono.rgba");
    Icon::from_rgba(RGBA.to_vec(), N, N).ok()
}

mod bloqueador {
    //! Bloquea anuncios y rastreadores antes de que se descarguen.
    use super::BLOQUEADOS;
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::*, WebResourceRequestedEventHandler, take_pwstr,
    };
    use windows::core::{HSTRING, Interface, PWSTR};
    use wry::{WebView, WebViewExtWindows};

    pub fn instalar(wv: &WebView) -> windows::core::Result<()> {
        let core = wv.webview();
        let env = wv.environment();
        unsafe {
            // Prevencion de rastreo estricta que trae el propio motor.
            if let Ok(c13) = core.cast::<ICoreWebView2_13>()
                && let Ok(perfil) = c13.Profile()
                && let Ok(p3) = perfil.cast::<ICoreWebView2Profile3>()
            {
                let _ = p3.SetPreferredTrackingPreventionLevel(
                    COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT,
                );
            }

            // Solo las peticiones a estos dominios pasan por nuestro codigo:
            // el resto de la navegacion no paga ningun coste extra.
            for d in BLOQUEADOS.iter() {
                for patron in [format!("*://*.{d}/*"), format!("*://{d}/*")] {
                    core.AddWebResourceRequestedFilter(
                        &HSTRING::from(patron),
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    )?;
                }
            }

            let mut token = 0i64;
            core.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut uri = PWSTR::null();
                    args.Request()?.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    if bloqueado(&uri) {
                        let r = env.CreateWebResourceResponse(
                            None,
                            403,
                            &HSTRING::from("Bloqueado"),
                            &HSTRING::new(),
                        )?;
                        args.SetResponse(&r)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    fn bloqueado(uri: &str) -> bool {
        let sin_esquema = uri.split_once("://").map(|(_, r)| r).unwrap_or(uri);
        let autoridad = sin_esquema.split(['/', '?', '#']).next().unwrap_or("");
        let host = autoridad.rsplit('@').next().unwrap_or("");
        let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
        BLOQUEADOS.iter().any(|d| {
            host == *d || host.ends_with(&format!(".{d}"))
        })
    }
}


#[cfg(test)]
mod pruebas {
    use super::direccion;

    #[test]
    fn decide_si_es_web_o_busqueda() {
        assert_eq!(direccion("wikipedia.org").as_deref(), Some("https://wikipedia.org"));
        assert_eq!(direccion("web.whatsapp.com/abc").as_deref(), Some("https://web.whatsapp.com/abc"));
        assert_eq!(direccion("localhost:3000").as_deref(), Some("http://localhost:3000"));
        assert_eq!(direccion("192.168.1.1").as_deref(), Some("http://192.168.1.1"));
        assert_eq!(direccion("http://neverssl.com").as_deref(), Some("http://neverssl.com"));
        assert_eq!(direccion("3.14"), None);
        assert_eq!(direccion("como hacer pan"), None);
        assert_eq!(direccion("youtube"), None);
        assert_eq!(direccion("node.js"), None);
        assert_eq!(direccion("main.py"), None);
        assert_eq!(direccion("archivo.txt"), None);
        assert_eq!(direccion("socket.io").as_deref(), Some("https://socket.io"));
        assert_eq!(direccion("allegro.pl").as_deref(), Some("https://allegro.pl"));
        assert_eq!(direccion("bancolombia.com.co").as_deref(), Some("https://bancolombia.com.co"));
        assert_eq!(direccion("docs.python.org").as_deref(), Some("https://docs.python.org"));
        assert_eq!(direccion("www.python.py").as_deref(), Some("https://www.python.py"));
        assert_eq!(direccion("ejemplo.museum/sala").as_deref(), Some("https://ejemplo.museum/sala"));
        assert_eq!(direccion("Google.COM").as_deref(), Some("https://Google.COM"));
    }
}
