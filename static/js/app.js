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

  function updateThemeButton(isDark) {
    document.querySelectorAll("[data-theme-toggle]").forEach(function (button) {
      button.setAttribute("aria-pressed", String(isDark));
      const label = button.querySelector("[data-theme-label]");
      if (label) label.textContent = isDark ? "Modo claro" : "Modo oscuro";
    });
  }

  updateThemeButton(document.documentElement.classList.contains("dark"));

  document.addEventListener("click", function (event) {
    const themeToggle = event.target.closest("[data-theme-toggle]");
    if (themeToggle) {
      const isDark = !document.documentElement.classList.contains("dark");
      document.documentElement.classList.toggle("dark", isDark);
      updateThemeButton(isDark);
      try {
        localStorage.setItem("comandera-theme", isDark ? "dark" : "light");
      } catch (error) {
        console.warn("No se pudo guardar la preferencia de tema.", error);
      }
      return;
    }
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

  const logoInput = document.getElementById("restaurant_logo_file");
  if (logoInput) {
    const logoValue = document.getElementById("restaurant_logo");
    const logoPreview = document.getElementById("restaurant-logo-preview");
    const logoPlaceholder = document.getElementById("restaurant-logo-placeholder");
    const logoError = document.getElementById("restaurant-logo-error");
    const removeLogo = document.querySelector("[data-remove-restaurant-logo]");

    logoInput.addEventListener("change", function () {
      const file = logoInput.files && logoInput.files[0];
      if (!file) return;
      if (file.size > 512 * 1024) {
        logoError.textContent = "El logo no puede superar los 512 KB.";
        logoError.classList.remove("hidden");
        logoInput.value = "";
        return;
      }
      if (!["image/png", "image/jpeg", "image/webp"].includes(file.type)) {
        logoError.textContent = "Selecciona una imagen PNG, JPG o WebP.";
        logoError.classList.remove("hidden");
        logoInput.value = "";
        return;
      }

      const reader = new FileReader();
      reader.onload = function () {
        if (typeof reader.result !== "string") {
          logoError.textContent = "No se pudo leer la imagen seleccionada.";
          logoError.classList.remove("hidden");
          return;
        }
        logoValue.value = reader.result;
        logoPreview.src = reader.result;
        logoPreview.classList.remove("hidden");
        logoPlaceholder.classList.add("hidden");
        if (removeLogo) removeLogo.checked = false;
        logoError.textContent = "";
        logoError.classList.add("hidden");
      };
      reader.onerror = function () {
        logoError.textContent = "No se pudo leer la imagen seleccionada.";
        logoError.classList.remove("hidden");
      };
      reader.readAsDataURL(file);
    });

    if (removeLogo) {
      removeLogo.addEventListener("change", function () {
        if (removeLogo.checked) {
          logoPreview.classList.add("hidden");
          logoPlaceholder.classList.remove("hidden");
        } else if (logoPreview.src === window.location.href || !logoPreview.getAttribute("src")) {
          logoPreview.classList.add("hidden");
          logoPlaceholder.classList.remove("hidden");
        } else {
          logoPreview.classList.remove("hidden");
          logoPlaceholder.classList.add("hidden");
        }
      });
    }
  }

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

  // Modal flotante (Propuesta B): carga contenido por HTMX o muestra un fragmento inline.
  function closeModal(modal) {
    if (!modal) return;
    modal.classList.remove("open");
    modal.style.display = "none";
    modal.setAttribute("aria-hidden", "true");
    if (!document.querySelector(".modal-backdrop.open")) {
      document.body.classList.remove("overflow-hidden");
    }
    const body = modal.querySelector("[data-modal-body]");
    if (body) body.innerHTML = '<div class="modal-loading">Cargando…</div>';
  }

  function openModalById(id) {
    const clean = (id || "").replace(/^#/, "");
    const modal = document.getElementById(clean);
    if (!modal) return null;
    modal.classList.add("open");
    modal.style.display = "flex";
    modal.setAttribute("aria-hidden", "false");
    document.body.classList.add("overflow-hidden");
    return modal;
  }

  function runInlineScripts(container) {
    container.querySelectorAll("script").forEach(function (old) {
      const s = document.createElement("script");
      if (old.src) { s.src = old.src; } else { s.textContent = old.textContent; }
      old.parentNode.replaceChild(s, old);
    });
  }

  function loadModalUrl(modal, url) {
    const body = modal.querySelector("[data-modal-body]");
    if (!body) return;
    body.innerHTML = '<div class="modal-loading">Cargando…</div>';
    modal.dataset.mode = "fetch";
    fetch(url, { headers: { "HX-Request": "true" }, credentials: "same-origin" })
      .then(function (r) {
        if (!r.ok) throw new Error("HTTP " + r.status);
        return r.text();
      })
      .then(function (html) {
        // Si llegó una página completa (layout), navegar como fallback.
        if (html.indexOf("<!doctype html>") !== -1 || html.indexOf("<html") !== -1) {
          window.location.href = url.replace(/[?&]modal=1(&|$)/, "$1").replace(/[?&]$/, "");
          return;
        }
        body.innerHTML = html;
        runInlineScripts(body);
        if (window.htmx && window.htmx.process) window.htmx.process(body);
        if (window.ComanderaPOS && window.ComanderaPOS.init) window.ComanderaPOS.init();
      })
      .catch(function (err) {
        console.error("Modal load failed", err);
        body.innerHTML = '<div class="p-6 text-center text-sm text-rose-600">No se pudo cargar la comanda. <button type="button" class="underline mt-3 block mx-auto" data-modal-close>Cerrar</button></div>';
      });
  }

  document.addEventListener("click", function (event) {
    const openBtn = event.target.closest("[data-modal-open]");
    if (openBtn) {
      const id = openBtn.getAttribute("data-modal-open");
      const modal = openModalById(id);
      if (!modal) return; // sin modal: dejar navegación normal
      event.preventDefault();
      const url = openBtn.getAttribute("data-modal-url") || openBtn.getAttribute("href");
      if (url) {
        loadModalUrl(modal, url);
      } else {
        modal.dataset.mode = "inline";
      }
      return;
    }
    const closeBtn = event.target.closest("[data-modal-close]");
    if (closeBtn) {
      closeModal(closeBtn.closest(".modal-backdrop"));
      return;
    }
    const backdrop = event.target.closest(".modal-backdrop");
    if (backdrop && event.target === backdrop) {
      closeModal(backdrop);
    }
  });

  document.addEventListener("keydown", function (event) {
    if (event.key !== "Escape") return;
    document.querySelectorAll(".modal-backdrop.open").forEach(function (m) { closeModal(m); });
  });

  // Tras un submit HTMX exitoso dentro del modal, refrescar tablero si aplica.
  document.body.addEventListener("htmx:afterRequest", function (event) {
    const detail = event.detail || {};
    if (!detail.successful) return;
    const elt = detail.elt;
    if (!elt || !elt.closest) return;
    const modal = elt.closest(".modal-backdrop");
    if (!modal || elt.tagName !== "FORM") return;
    const xhr = detail.xhr;
    const hxRedirect = xhr && xhr.getResponseHeader("HX-Redirect");
    const status = xhr ? xhr.status : 0;
    if (hxRedirect || (status >= 200 && status < 400)) {
      closeModal(modal);
      const board = document.getElementById("board-grid");
      if (board && window.htmx && window.htmx.ajax) {
        window.htmx.ajax("GET", "/tablero/fragmento", { target: board, swap: "outerHTML" });
      } else if (window.location.pathname === "/tablero") {
        window.location.reload();
      }
    }
  });


  // Persistencia del último filtro de categorías en el POS no es necesaria:
  // el estado vive en memoria durante la creación de la comanda.
  window.ComanderaUI = { toggleSidebar };
})();
