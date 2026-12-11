// Sugerencias de busqueda de Berners (como el desplegable de Google).
// Se activa en cualquier <form data-sugerir> que tenga un <input name="q">.
(() => {
  const ESTILO = `
    form[data-sugerir] { position: relative; }
    form[data-sugerir].sg-abierto input[name=q] {
      border-color: #111; border-bottom-color: transparent;
      border-bottom-left-radius: 0; border-bottom-right-radius: 0;
    }
    .sg { display: none; position: absolute; left: 0; right: 0; top: 100%; z-index: 50;
      background: #fff; border: 1px solid #111; border-top: 0;
      border-radius: 0 0 var(--sg-r) var(--sg-r); padding: 0 0 10px; overflow: hidden;
      box-shadow: 0 8px 18px rgba(0,0,0,.08); }
    .sg::before { content: ""; display: block; height: 1px; background: #e6e6e6; margin: 0 18px 6px; }
    form.sg-abierto .sg { display: block; }
    .sg-i { display: flex; align-items: center; gap: 14px; padding: 0 18px 0 20px; height: 38px;
      cursor: pointer; color: #222; font-size: 15px; text-align: left; }
    .sg-i.sel, .sg-i:hover { background: #f1f1f1; }
    .sg-i svg { flex: none; width: 16px; height: 16px; fill: none; stroke: #8a8a8a; stroke-width: 1.75; stroke-linecap: round; stroke-linejoin: round; }
    .sg-t { flex: 1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .sg-t b { font-weight: 600; }
    /* Quitar del historial: una X que solo sale al pasar por la fila (como en la barra de arriba). */
    .sg-x { flex: none; width: 26px; height: 26px; border: 0; background: none; color: #999; cursor: pointer; padding: 0; border-radius: 6px; visibility: hidden; }
    .sg-i:hover .sg-x, .sg-i.sel .sg-x { visibility: visible; }
    .sg-i .sg-x svg { display: block; width: 14px; height: 14px; margin: auto; stroke: currentColor; }
    .sg-x:hover { color: #111; background: #e4e4e4; }
    @media (prefers-color-scheme: dark) {
      form[data-sugerir].sg-abierto input[name=q] { border-color: #d8d8d6; border-bottom-color: transparent; }
      .sg { background: #2c2c2f; border-color: #d8d8d6; box-shadow: 0 8px 18px rgba(0,0,0,.4); }
      .sg::before { background: #3a3a3d; }
      .sg-i { color: #e8e8e6; }
      .sg-i.sel, .sg-i:hover { background: #38383b; }
      .sg-i svg { stroke: #a0a0a0; }
      .sg-x { color: #9a9a9a; } .sg-x:hover { color: #fff; background: #46464a; }
    }
  `;
  const LUPA = '<svg viewBox="0 0 24 24"><circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/></svg>';
  const RELOJ = '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/><path d="M12 6v6l4 2"/></svg>';
  const X = '<svg viewBox="0 0 24 24"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>';

  document.head.insertAdjacentHTML('beforeend', '<style>' + ESTILO + `
    html, body, header, input, main, nav a, .aviso, .fila, .r p, .r .s, .r .n, footer, .lupa, img, button {
      transition: background-color .3s ease, color .3s ease, border-color .3s ease, stroke .3s ease, filter .3s ease; }
    form.sg-abierto .sg { animation: sg-bajar .14s ease-out; }
    @keyframes sg-bajar { from { opacity: 0; clip-path: inset(0 0 100% 0); } to { opacity: 1; clip-path: inset(0); } }
  </style>`);

  document.querySelectorAll('form[data-sugerir]').forEach(iniciar);

  function esc(s) {
    return s.replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  }

  // Como Google: lo que ya escribiste va normal y lo que se completa, en negrita.
  function resaltar(texto, escrito) {
    const e = escrito.trim().toLowerCase();
    if (e && texto.toLowerCase().startsWith(e)) {
      return esc(texto.slice(0, e.length)) + '<b>' + esc(texto.slice(e.length)) + '</b>';
    }
    return esc(texto);
  }

  function iniciar(form) {
    const input = form.querySelector('input[name=q]');
    const lista = document.createElement('div');
    lista.className = 'sg';
    lista.setAttribute('role', 'listbox');
    form.appendChild(lista);
    form.style.setProperty('--sg-r', getComputedStyle(input).borderTopLeftRadius);

    let items = [];       // [{texto, historial}]
    let sel = -1;         // elemento resaltado con las flechas
    let escrito = input.value;
    let peticion = null;
    let espera = null;

    const abierta = () => form.classList.contains('sg-abierto');
    const cerrar = () => { form.classList.remove('sg-abierto'); sel = -1; };

    function pintar() {
      if (!items.length || document.activeElement !== input) return cerrar();
      lista.innerHTML = items.map((it, i) =>
        `<div class="sg-i${it.historial ? ' sg-h' : ''}${i === sel ? ' sel' : ''}" data-i="${i}" role="option">` +
        (it.historial ? RELOJ : LUPA) +
        `<span class="sg-t">${resaltar(it.texto, escrito)}</span>` +
        (it.historial ? '<button class="sg-x" type="button" title="Quitar del historial">' + X + '</button>' : '') +
        '</div>'
      ).join('');
      form.classList.add('sg-abierto');
    }

    async function pedir() {
      const q = input.value;
      if (peticion) peticion.abort();
      // Con la barra vacia no sale nada (debajo estan los accesos directos): solo al escribir.
      if (!q.trim()) { items = []; return cerrar(); }
      peticion = new AbortController();
      try {
        const r = await fetch('/sugerir?q=' + encodeURIComponent(q), { signal: peticion.signal });
        const d = await r.json();
        if (input.value !== q) return;
        const vistos = new Set();
        items = [];
        for (const t of d.historial) { vistos.add(t.toLowerCase()); items.push({ texto: t, historial: true }); }
        for (const t of d.web) {
          if (items.length >= 9) break;
          if (!vistos.has(t.toLowerCase())) { vistos.add(t.toLowerCase()); items.push({ texto: t, historial: false }); }
        }
        sel = -1;
        pintar();
      } catch (e) { /* peticion cancelada o sin conexion: no pasa nada */ }
    }

    function mover(paso) {
      if (!items.length) return;
      sel += paso;
      if (sel >= items.length) sel = -1;
      if (sel < -1) sel = items.length - 1;
      input.value = sel === -1 ? escrito : items[sel].texto;
      pintar();
    }

    input.addEventListener('input', () => {
      escrito = input.value;
      clearTimeout(espera);
      espera = setTimeout(pedir, 80);
    });
    input.addEventListener('focus', () => { escrito = input.value; pedir(); });
    input.addEventListener('blur', () => setTimeout(cerrar, 120));
    input.addEventListener('keydown', e => {
      if (e.key === 'ArrowDown') { e.preventDefault(); abierta() ? mover(1) : pedir(); }
      else if (e.key === 'ArrowUp' && abierta()) { e.preventDefault(); mover(-1); }
      else if (e.key === 'Escape' && abierta()) { e.preventDefault(); input.value = escrito; cerrar(); }
    });

    lista.addEventListener('mousedown', e => {
      const fila = e.target.closest('.sg-i');
      if (!fila) return;
      e.preventDefault(); // que el input no pierda el foco
      const it = items[+fila.dataset.i];
      if (e.target.closest('.sg-x')) {
        fetch('/sugerir?quitar=' + encodeURIComponent(it.texto)).then(pedir);
        return;
      }
      input.value = it.texto;
      cerrar();
      form.requestSubmit ? form.requestSubmit() : form.submit();
    });
  }
})();
