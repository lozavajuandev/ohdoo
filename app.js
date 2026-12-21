const $ = (s) => document.querySelector(s);
const html = document.documentElement;
let en = location.hash === "#en",
  current = 0;
const t = (es, english) => (en ? english : es);
const samples = () => [
  [
    "#a35997",
    "Lila Studio",
    t("Ventas", "Sales"),
    t("Pedidos de venta", "Sales orders"),
    [t("Cliente", "Customer"), t("Importe", "Total"), t("Estado", "Status")],
    [
      ["Casa Pino", "$ 1,240", t("Confirmado", "Confirmed")],
      ["Menta Café", "$ 760", t("En revisión", "In review")],
      ["Lino Taller", "$ 480", t("Borrador", "Draft")],
    ],
  ],
  [
    "#29857d",
    "Bosque",
    t("Inventario", "Stock"),
    t("Existencias", "Stock on hand"),
    [t("Producto", "Product"), t("Unidades", "Units"), t("Estado", "Status")],
    [
      [t("Mesa de roble", "Oak table"), "38", t("Disponible", "In stock")],
      [t("Lámpara", "Lamp"), "4", t("Reponer", "Reorder")],
      [t("Silla de lino", "Linen chair"), "16", t("Reservado", "Reserved")],
    ],
  ],
  [
    "#d58439",
    "Estudio Sol",
    t("Facturas", "Invoices"),
    t("Facturas de clientes", "Customer invoices"),
    [t("Número", "Number"), t("Total", "Total"), t("Estado", "Status")],
    [
      ["INV/0312", "$ 980", t("Pagada", "Paid")],
      ["INV/0311", "$ 420", t("Pendiente", "Pending")],
      ["INV/0310", "$ 650", t("Borrador", "Draft")],
    ],
  ],
];
const dot = (i) =>
  '<i class="dot" style="--dot:' +
  samples()[i][0] +
  '" aria-hidden="true"></i>';
function choose(i, focus = true) {
  current = i;
  const [, company, , title, labels, rows] = samples()[i];
  $("#tabs").innerHTML = samples()
    .map(
      (item, j) =>
        `<button role="tab" id="tab${j}" aria-controls="panel" aria-selected="${i === j}" tabindex="${i === j ? 0 : -1}">${dot(j)}${item[2]}</button>`,
    )
    .join("");
  [...$("#tabs").children].forEach(
    (item, j) => (item.onclick = () => choose(j)),
  );
  $("#panel").setAttribute("aria-labelledby", "tab" + i);
  $("#panel").innerHTML =
    `<div class="account">${dot(i)}${company}<span>${t("Cuenta", "Account")} 0${i + 1}</span></div><h3>${title}</h3><table><thead><tr>${labels.map((l) => '<th scope="col">' + l + "</th>").join("")}</tr></thead><tbody>${rows.map((r) => "<tr><td>" + r[0] + "</td><td>" + r[1] + "</td><td><span>" + r[2] + "</span></td></tr>").join("")}</tbody></table>`;
  if (focus) $("#tab" + i).focus({ preventScroll: true });
}
function language() {
  html.lang = en ? "en" : "es";
  document.title = t(
    "Ohdoo · Varias cuentas de Odoo en una ventana",
    "Ohdoo · Multiple Odoo accounts in one window",
  );
  document.querySelectorAll("[data-en]").forEach((el) => {
    el.dataset.es ??= el.textContent;
    el.textContent = en ? el.dataset.en : el.dataset.es;
  });
  document.querySelectorAll("[data-en-aria]").forEach((el) => {
    el.dataset.esAria ??= el.getAttribute("aria-label");
    el.setAttribute("aria-label", en ? el.dataset.enAria : el.dataset.esAria);
  });
  $("#language").textContent = t("EN", "ES");
  $("#language").lang = t("en", "es");
  $("#language").setAttribute("aria-label", t("English", "Español"));
  choose(current, false);
}
$("#language").onclick = () => {
  en = !en;
  language();
};
$("#side").onclick = () => {
  const side = $(".window").classList.toggle("side");
  $("#side").setAttribute("aria-pressed", String(side));
  $("#tabs").setAttribute("aria-orientation", side ? "vertical" : "horizontal");
};
$("#tabs").onkeydown = (e) => {
  const next = {
    ArrowLeft: (current + 2) % 3,
    ArrowRight: (current + 1) % 3,
    ArrowDown: (current + 1) % 3,
    ArrowUp: (current + 2) % 3,
    Home: 0,
    End: 2,
  }[e.key];
  if (next !== undefined) {
    e.preventDefault();
    choose(next);
  }
};
const field = $("dialog input"),
  modal = $("dialog");
const clean = (s) =>
  s
    .toLowerCase()
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "");
function search() {
  const output = $("#results");
  output.replaceChildren();
  samples().forEach((item, i) => {
    if (!clean(item.slice(1, 4).join(" ")).includes(clean(field.value.trim())))
      return;
    const b = document.createElement("button");
    b.innerHTML = dot(i) + item[1] + " · " + item[2];
    b.onclick = () => {
      modal.close();
      choose(i);
    };
    output.append(b);
  });
  if (!output.childElementCount)
    output.textContent = t("Sin resultados", "No results");
}
field.oninput = search;
field.onkeydown = (e) => {
  if (e.key === "Enter") $("#results button")?.click();
};
$("#search").onclick = () => {
  modal.showModal();
  field.value = "";
  search();
  field.focus();
};
$("#close").onclick = () => modal.close();
document.addEventListener("keydown", (e) => {
  if (
    (e.metaKey || e.ctrlKey) &&
    e.shiftKey &&
    e.key.toLowerCase() === "k" &&
    !modal.open
  ) {
    e.preventDefault();
    $("#search").click();
  }
});
const motion = matchMedia("(prefers-reduced-motion: reduce)");
document.addEventListener("pointermove", (e) => {
  if (motion.matches || e.pointerType !== "mouse") return;
  const r = $(".friend").getBoundingClientRect();
  const x = e.clientX - r.left - r.width / 2,
    y = e.clientY - r.top - r.height * 0.5;
  const len = Math.max(170, Math.hypot(x, y));
  $("#pupils").setAttribute(
    "transform",
    "translate(" + (x * 9) / len + " " + ((y * 9) / len - 7) + ")",
  );
});
language();
