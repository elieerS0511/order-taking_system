// Comportamiento general de la interfaz.
(function () {
  "use strict";

  function toggleSidebar(force) {
    const sidebar = document.getElementById("sidebar");
    const overlay = document.getElementById("sidebar-overlay");
    if (!sidebar) return;
    const open = force !== undefined ? force : sidebar.classList.contains("-translate-x-full");
    sidebar.classList.toggle("-translate-x-full", !open);
    if (overlay) overlay.classList.toggle("hidden", !open);
    document.body.classList.toggle("overflow-hidden", open && window.innerWidth < 1024);
  }

  document.addEventListener("click", function (event) {
    const target = event.target.closest("[data-sidebar-toggle]");
    if (target) {
      toggleSidebar();
      return;
    }
    if (event.target.id === "sidebar-overlay") {
      toggleSidebar(false);
      return;
    }
    const opener = event.target.closest("[data-dialog-open]");
    if (opener) {
      document.querySelector(opener.getAttribute("data-dialog-open"))?.showModal();
      return;
    }
    const closer = event.target.closest("[data-dialog-close]");
    if (closer) {
      closer.closest("dialog")?.close();
      return;
    }
    const dismiss = event.target.closest("[data-dismiss]");
    if (dismiss) {
      dismiss.closest(".flash-ok, .flash-error")?.remove();
      return;
    }
    const print = event.target.closest("[data-print]");
    if (print) window.print();
  });

  document.querySelectorAll("dialog").forEach(function (dialog) {
    dialog.addEventListener("click", function (event) {
      if (event.target === dialog) dialog.close();
    });
  });

  document.querySelectorAll("form[data-confirm]").forEach(function (form) {
    form.addEventListener("submit", function (event) {
      if (!window.confirm(form.getAttribute("data-confirm"))) {
        event.preventDefault();
        event.stopImmediatePropagation();
      }
    });
  });

  // Filtro de tablas/listas: input[data-filter-input] + filas[data-filter-row]
  document.querySelectorAll("[data-filter-input]").forEach(function (input) {
    const rows = document.querySelectorAll("[data-filter-row]");
    input.addEventListener("input", function () {
      const needle = input.value.trim().toLowerCase();
      rows.forEach(function (row) {
        row.classList.toggle("hidden", needle !== "" && !row.textContent.toLowerCase().includes(needle));
      });
    });
  });

  // Persistencia del último filtro de categorías en el POS no es necesaria:
  // el estado vive en memoria durante la creación de la comanda.
  window.ComanderaUI = { toggleSidebar };
})();
