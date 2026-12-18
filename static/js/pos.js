// Carrito del wizard de comandas.
(function () {
  "use strict";

  function initPos() {
  const app = document.getElementById("pos-app");
  if (!app || app.dataset.posReady === "1") return;
  if (!app.dataset.catalog) return; // aún no cargado
  app.dataset.posReady = "1";

  const catalog = JSON.parse(app.getAttribute("data-catalog") || "[]");
  const existing = JSON.parse(app.getAttribute("data-cart") || "[]");
  const isEdit = app.getAttribute("data-mode") === "edit";
  const currency = app.getAttribute("data-currency") || "$";

  const state = {
    category: "all",
    search: "",
    lines: existing.map(function (item) {
      return {
        key: "x-" + item.item_id,
        itemId: item.item_id,
        productId: null,
        name: item.name,
        price: parseFloat(item.price_raw),
        qty: parseFloat(item.quantity),
        notes: item.notes || "",
        existing: true,
        removed: false,
        isNew: !!item.is_new,
        status: item.status,
        originalNotes: item.notes || "",
      };
    }),
  };

  const el = {
    grid: document.getElementById("product-grid"),
    chips: document.getElementById("category-chips"),
    search: document.getElementById("product-search"),
    cart: document.getElementById("cart-lines"),
    count: document.getElementById("cart-count"),
    total: document.getElementById("cart-total"),
    itemsInput: document.getElementById("items-input"),
    removeInput: document.getElementById("remove-input"),
    modifyInput: document.getElementById("modify-input"),
    empty: document.getElementById("cart-empty"),
    error: document.getElementById("pos-error"),
    form: document.getElementById("pos-form"),
  };

  const documentInput = document.getElementById("document");
  const documentType = document.getElementById("document_type");
  if (documentInput && documentType) {
    documentType.addEventListener("change", function () {
      if (documentType.value) {
        documentType.removeAttribute("aria-invalid");
        hideError();
      }
    });
    documentInput.addEventListener("input", function () {
      documentInput.removeAttribute("aria-invalid");
    });
  }

  function money(value) {
    return currency + value.toLocaleString("es-VE", {
      minimumFractionDigits: 2,
      maximumFractionDigits: 2,
    });
  }

  function escapeHtml(value) {
    return String(value)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#039;");
  }

  function categories() {
    const map = new Map();
    catalog.forEach(function (p) {
      if (!map.has(p.category_id)) map.set(p.category_id, p.category);
    });
    return Array.from(map.entries());
  }

  function renderChips() {
    const counts = new Map();
    catalog.forEach(function (p) {
      counts.set(p.category_id, (counts.get(p.category_id) || 0) + 1);
    });
    let html = '<button type="button" class="nav-chip nav-chip-active" data-category="all">Todos</button>';
    categories().forEach(function (entry) {
      const id = entry[0];
      const name = entry[1];
      html +=
        '<button type="button" class="nav-chip" data-category="' +
        escapeHtml(id) +
        '">' +
        escapeHtml(name) +
        ' <span class="ml-1 text-xs opacity-60">' +
        (counts.get(id) || 0) +
        "</span></button>";
    });
    el.chips.innerHTML = html;
  }

  function filteredProducts() {
    return catalog.filter(function (p) {
      if (state.category !== "all" && p.category_id !== state.category) return false;
      if (state.search) {
        const q = state.search.toLowerCase();
        return p.name.toLowerCase().includes(q) || p.category.toLowerCase().includes(q);
      }
      return true;
    });
  }

  function renderProducts() {
    const products = filteredProducts();
    if (!products.length) {
      el.grid.innerHTML =
        '<p class="col-span-full rounded-xl border border-dashed border-slate-300 p-8 text-center text-sm text-slate-500">No hay productos que coincidan con el filtro.</p>';
      return;
    }
    el.grid.innerHTML = products
      .map(function (p) {
        const stock = parseFloat(p.stock);
        const low = stock <= 0;
        const badges = [];
        if (p.kind === "drink") badges.push("Bebida");
        if (p.kind === "dessert") badges.push("Postre");
        if (p.prepared) badges.push("Preparado");
        return (
          '<button type="button" class="product-tile" data-add="' +
          escapeHtml(p.id) +
          '">' +
          '<span class="line-clamp-2 text-sm font-semibold text-slate-900">' +
          escapeHtml(p.name) +
          "</span>" +
          '<span class="flex items-center justify-between gap-2">' +
          '<span class="text-sm font-bold text-amber-600">' +
          money(p.price_raw ? parseFloat(p.price_raw) : 0) +
          "</span>" +
          '<span class="text-[11px] ' +
          (low ? "text-rose-600" : "text-slate-400") +
          '">' +
          (low ? "sin stock" : stock + " " + escapeHtml(p.unit)) +
          "</span></span>" +
          (badges.length
            ? '<span class="mt-1 text-[10px] font-semibold uppercase tracking-wide text-slate-400">' +
              badges.join(" · ") +
              "</span>"
            : "") +
          "</button>"
        );
      })
      .join("");
  }

  function activeLines() {
    return state.lines.filter(function (line) {
      return !line.removed;
    });
  }

  function renderCart() {
    const lines = activeLines();
    el.count.textContent = String(lines.length);
    const total = lines.reduce(function (sum, line) {
      return sum + line.price * line.qty;
    }, 0);
    el.total.textContent = money(total);
    el.empty.classList.toggle("hidden", lines.length > 0);

    el.cart.innerHTML = lines
      .map(function (line) {
        const index = state.lines.indexOf(line);
        return (
          '<div class="rounded-xl border border-slate-200 bg-white p-3">' +
          '<div class="flex items-start justify-between gap-2">' +
          '<div class="min-w-0">' +
          '<p class="truncate text-sm font-semibold text-slate-900">' +
          escapeHtml(line.name) +
          "</p>" +
          '<p class="text-xs text-slate-500">' +
          (line.existing ? "Ya en la comanda" : "Nuevo") +
          (line.isNew ? ' · <span class="font-semibold text-amber-600">agregado</span>' : "") +
          "</p></div>" +
          '<button type="button" class="btn btn-ghost btn-sm !px-2 text-rose-600" data-remove-line="' +
          index +
          '" title="Quitar">&times;</button></div>' +
          '<div class="mt-2 flex items-center justify-between gap-2">' +
          (line.existing
            ? '<span class="text-xs text-slate-500">Cantidad ' + line.qty + "</span>"
            : '<div class="flex items-center gap-1">' +
              '<button type="button" class="h-7 w-7 rounded-lg border border-slate-300 text-sm font-bold text-slate-600 hover:bg-slate-100" data-qty="' +
              index +
              '" data-delta="-1">−</button>' +
              '<span class="w-8 text-center text-sm font-semibold">' +
              line.qty +
              "</span>" +
              '<button type="button" class="h-7 w-7 rounded-lg border border-slate-300 text-sm font-bold text-slate-600 hover:bg-slate-100" data-qty="' +
              index +
              '" data-delta="1">+</button></div>') +
          '<span class="text-sm font-bold text-slate-900">' +
          money(line.price * line.qty) +
          "</span></div>" +
          '<input type="text" maxlength="200" placeholder="Nota para cocina (sin cebolla…)" class="input mt-2 !py-1.5 text-xs" data-note="' +
          index +
          '" value="' +
          escapeHtml(line.notes) +
          '">' +
          "</div>"
        );
      })
      .join("");

    el.cart.querySelectorAll("[data-note]").forEach(function (input) {
      input.addEventListener("input", function () {
        const line = state.lines[Number(input.getAttribute("data-note"))];
        if (line) line.notes = input.value;
      });
    });
  }

  function addProduct(productId) {
    const product = catalog.find(function (p) { return p.id === productId; });
    if (!product) return;
    const same = state.lines.find(function (line) {
      return !line.existing && !line.removed && line.productId === productId && !line.notes;
    });
    if (same) {
      same.qty += 1;
    } else {
      state.lines.push({
        key: "n-" + Date.now() + "-" + Math.random().toString(36).slice(2, 7),
        itemId: null,
        productId: product.id,
        name: product.name,
        price: parseFloat(product.price_raw || "0"),
        qty: 1,
        notes: "",
        existing: false,
        removed: false,
        isNew: !isEdit,
        status: "pending",
      });
    }
    hideError();
    renderCart();
  }

  function hideError() {
    if (el.error) el.error.classList.add("hidden");
    clearFieldErrors();
  }

  function showError(message) {
    if (!el.error) return;
    el.error.textContent = message;
    el.error.classList.remove("hidden");
  }

  function fieldLabel(field) {
    if (!field || !field.id) return "requerido";
    const label = el.form.querySelector('label[for="' + field.id + '"]');
    return label ? label.textContent.replace("*", "").trim() : (field.name || "requerido");
  }

  function clearFieldErrors() {
    if (!el.form) return;
    el.form.querySelectorAll("[aria-invalid='true']").forEach(function (field) {
      field.removeAttribute("aria-invalid");
    });
  }

  function ensureAlertDialog() {
    let dialog = document.getElementById("pos-alert-dialog");
    if (dialog) return dialog;
    dialog = document.createElement("dialog");
    dialog.id = "pos-alert-dialog";
    dialog.className = "w-full max-w-sm rounded-2xl p-0 backdrop:bg-slate-950/50";
    dialog.innerHTML =
      '<div class="card-pad">' +
      '<div class="flex items-start gap-3">' +
      '<div class="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-rose-100 text-rose-600">' +
      '<svg class="h-5 w-5" fill="none" viewBox="0 0 24 24" stroke="currentColor" stroke-width="2"><path stroke-linecap="round" stroke-linejoin="round" d="M12 9v3m0 4h.01M10.29 3.86l-7.5 13A1 1 0 003.67 18.5h16.66a1 1 0 00.88-1.64l-7.5-13a1 1 0 00-1.74 0z"/></svg>' +
      '</div>' +
      '<div class="min-w-0">' +
      '<h3 class="text-base font-bold text-slate-900">Faltan datos en la comanda</h3>' +
      '<p id="pos-alert-message" class="mt-2 text-sm text-slate-600"></p>' +
      '</div></div>' +
      '<div class="mt-5 flex justify-end"><button type="button" id="pos-alert-ok" class="btn btn-primary">Entendido</button></div>' +
      '</div>';
    document.body.appendChild(dialog);
    dialog.querySelector("#pos-alert-ok").addEventListener("click", function () { dialog.close(); });
    dialog.addEventListener("click", function (event) {
      if (event.target === dialog) dialog.close();
    });
    return dialog;
  }

  function showAlert(message) {
    showError(message);
    const dialog = ensureAlertDialog();
    const msg = dialog.querySelector("#pos-alert-message");
    if (msg) msg.textContent = message;
    if (typeof dialog.showModal === "function") {
      if (!dialog.open) dialog.showModal();
    } else {
      window.alert(message);
    }
  }

  function focusField(field) {
    if (!field || typeof field.focus !== "function") return;
    try { field.focus({ preventScroll: false }); } catch (_e) { field.focus(); }
    if (typeof field.scrollIntoView === "function") {
      field.scrollIntoView({ block: "center", behavior: "smooth" });
    }
  }

  function failValidation(message, field) {
    if (field) field.setAttribute("aria-invalid", "true");
    showAlert(message);
    focusField(field);
    return false;
  }

  function validateRequiredFields() {
    clearFieldErrors();
    const requiredFields = el.form.querySelectorAll("[required]");
    for (const field of requiredFields) {
      const value = (field.value || "").trim();
      const isEmpty = field.type === "checkbox" ? !field.checked : value === "";
      if (!isEmpty && field.checkValidity()) continue;
      const label = fieldLabel(field);
      return failValidation("Falta por llenar el siguiente campo: " + label + ".", field);
    }

    if (documentInput && documentType && !documentType.disabled) {
      const hasDoc = (documentInput.value || "").trim() !== "";
      const hasType = (documentType.value || "").trim() !== "";
      if (hasDoc && !hasType) {
        return failValidation("Falta por llenar el siguiente campo: Tipo de documento (Venezolano, Extranjero o Jurídico).", documentType);
      }
    }
    return true;
  }

  el.grid.addEventListener("click", function (event) {
    const button = event.target.closest("[data-add]");
    if (button) addProduct(button.getAttribute("data-add"));
  });

  el.chips.addEventListener("click", function (event) {
    const button = event.target.closest("[data-category]");
    if (!button) return;
    state.category = button.getAttribute("data-category");
    el.chips.querySelectorAll("[data-category]").forEach(function (chip) {
      chip.classList.toggle("nav-chip-active", chip === button);
    });
    renderProducts();
  });

  el.search.addEventListener("input", function () {
    state.search = el.search.value.trim();
    renderProducts();
  });

  el.cart.addEventListener("click", function (event) {
    const remove = event.target.closest("[data-remove-line]");
    if (remove) {
      const index = Number(remove.getAttribute("data-remove-line"));
      const line = state.lines[index];
      if (!line) return;
      if (line.existing) {
        line.removed = true;
      } else {
        state.lines.splice(index, 1);
      }
      renderCart();
      return;
    }
    const qtyButton = event.target.closest("[data-qty]");
    if (qtyButton) {
      const index = Number(qtyButton.getAttribute("data-qty"));
      const delta = Number(qtyButton.getAttribute("data-delta"));
      const line = state.lines[index];
      if (!line || line.existing) return;
      line.qty = Math.max(1, Math.min(99, line.qty + delta));
      renderCart();
    }
  });

  function setSubmitting(form, submitting) {
    const submit = form ? form.querySelector('button[type="submit"]') : null;
    if (!submit) return;
    if (submitting) {
      if (!submit.dataset.originalText) submit.dataset.originalText = submit.textContent.trim();
      submit.disabled = true;
      submit.textContent = "Guardando…";
    } else {
      submit.disabled = false;
      submit.textContent = submit.dataset.originalText || (isEdit ? "Guardar modificación" : "Confirmar y enviar a cocina");
    }
  }

  if (el.form) {
    el.form.addEventListener("submit", function (event) {
      hideError();
      if (!validateRequiredFields()) {
        event.preventDefault();
        event.stopPropagation();
        setSubmitting(el.form, false);
        return;
      }

      const lines = activeLines();
      if (!lines.length) {
        event.preventDefault();
        event.stopPropagation();
        showAlert("Falta por llenar el siguiente campo: productos de la comanda. Agrega al menos un producto.");
        setSubmitting(el.form, false);
        return;
      }
      const newItems = lines
        .filter(function (line) { return !line.existing; })
        .map(function (line) {
          return {
            product_id: line.productId,
            quantity: line.qty,
            notes: line.notes || null,
          };
        });
      const removed = state.lines
        .filter(function (line) { return line.existing && line.removed; })
        .map(function (line) { return line.itemId; });

      const modifiedNotes = state.lines
        .filter(function (line) {
          return line.existing && !line.removed && line.notes !== line.originalNotes;
        })
        .map(function (line) {
          return { id: line.itemId, notes: line.notes || null };
        });

      if (isEdit && !newItems.length && !removed.length && !modifiedNotes.length) {
        event.preventDefault();
        event.stopPropagation();
        showAlert("No hay cambios para guardar. Agrega, quita o edita la nota de algún producto.");
        setSubmitting(el.form, false);
        return;
      }

      el.itemsInput.value = JSON.stringify(newItems);
      el.removeInput.value = removed.join(",");
      el.modifyInput.value = JSON.stringify(modifiedNotes);
      setSubmitting(el.form, true);
    });
  }

  renderChips();
  renderProducts();
  renderCart();
  }

  function extractErrorMessage(xhr) {
    if (!xhr) return "";
    const text = (xhr.responseText || "").trim();
    if (!text) return "";
    try {
      const doc = new DOMParser().parseFromString(text, "text/html");
      const msg = doc.querySelector("p.text-sm") || doc.querySelector("[role='alert']") || doc.querySelector("main p");
      const value = msg ? msg.textContent.trim() : "";
      if (value && value.toLowerCase() !== "cargando…") return value;
    } catch (_e) {}
    return "";
  }

  function resetPosForm(form, message) {
    if (!form || form.id !== "pos-form") return;
    const submit = form.querySelector('button[type="submit"]');
    if (submit) {
      submit.disabled = false;
      const app = form.closest("#pos-app") || document.getElementById("pos-app");
      const editMode = !!(app && app.dataset.mode === "edit");
      submit.textContent = submit.dataset.originalText || (editMode ? "Guardar modificación" : "Confirmar y enviar a cocina");
    }
    const finalMessage = message || "No se pudo guardar la comanda. Revisa los datos e intenta de nuevo.";
    showAlert(finalMessage);
  }

  window.ComanderaPOS = { init: initPos };
  document.body.addEventListener("htmx:afterRequest", function (event) {
    const detail = event.detail || {};
    const form = detail.elt;
    if (detail.successful || !form || form.id !== "pos-form") return;
    const message = extractErrorMessage(detail.xhr) || "No se pudo guardar la comanda. Revisa los datos e intenta de nuevo.";
    resetPosForm(form, message);
  });

  ["htmx:responseError", "htmx:sendError", "htmx:timeout"].forEach(function (eventName) {
    document.body.addEventListener(eventName, function (event) {
      const detail = event.detail || {};
      const form = detail.elt;
      if (!form || form.id !== "pos-form") return;
      const message = eventName === "htmx:timeout"
        ? "La solicitud tardó demasiado. Verifica tu conexión e intenta de nuevo."
        : (extractErrorMessage(detail.xhr) || "No se pudo guardar la comanda. Verifica la conexión e intenta de nuevo.");
      resetPosForm(form, message);
    });
  });

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initPos);
  } else {
    initPos();
  }
  document.body.addEventListener("htmx:afterSwap", function (event) {
    if (event.target && event.target.querySelector && event.target.querySelector("#pos-app")) {
      // reset ready flag on newly swapped content
      var app = event.target.querySelector("#pos-app");
      if (app) app.dataset.posReady = "0";
      initPos();
    }
  });
})();
