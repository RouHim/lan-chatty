/* lan-chatty client: vanilla JS, talks to /api/* and the /api/events SSE stream. */
"use strict";

const $ = (sel) => document.querySelector(sel);

function uuid() {
  // crypto.randomUUID exists only in secure contexts; we serve plain HTTP on the LAN
  if (typeof crypto !== "undefined" && crypto.randomUUID) return crypto.randomUUID();
  const b = new Uint8Array(16);
  crypto.getRandomValues(b);
  b[6] = (b[6] & 0x0f) | 0x40;
  b[8] = (b[8] & 0x3f) | 0x80;
  const h = Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

const store = {
  get session() {
    let s = localStorage.getItem("lc.session");
    if (!s) {
      s = uuid();
      localStorage.setItem("lc.session", s);
    }
    return s;
  },
  get name() {
    return localStorage.getItem("lc.name") || "";
  },
  set name(v) {
    localStorage.setItem("lc.name", v);
  },
};

let es = null;
const polls = new Map(); // id -> poll object

/* ---------- toasts ---------- */
function toast(message) {
  const box = $("#toasts");
  const el = document.createElement("div");
  el.className = "toast";
  el.textContent = message;
  box.appendChild(el);
  setTimeout(() => {
    el.classList.add("out");
    el.addEventListener("animationend", () => el.remove(), { once: true });
    setTimeout(() => el.remove(), 300); // fallback if animation events don't fire
  }, 4000);
}

/* ---------- api helpers ---------- */
async function api(path, options = {}) {
  const res = await fetch(path, options);
  const text = await res.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = null;
  }
  if (!res.ok) {
    throw new Error((data && data.error) || `request failed (${res.status})`);
  }
  return data;
}

function postJson(path, body) {
  return api(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

/* ---------- name gate ---------- */
const gateOpen = (gate) => !gate.classList.contains("hidden") && !gate.classList.contains("leaving");

function syncInert() {
  // keep keyboard focus and AT inside a dialog while it is up
  const blocked = gateOpen($("#name-gate")) || gateOpen($("#poll-modal"));
  $(".topbar").inert = blocked;
  $(".layout").inert = blocked;
}

function showGateEl(gate) {
  gate.classList.remove("hidden", "leaving");
}

function hideGateEl(gate) {
  if (gate.classList.contains("hidden") || gate.classList.contains("leaving")) return;
  gate.classList.add("leaving"); // CSS fades the overlay out over 200ms
  setTimeout(() => {
    if (gate.classList.contains("leaving")) {
      gate.classList.add("hidden");
      gate.classList.remove("leaving");
      syncInert();
    }
  }, 200);
}

function setGate(open) {
  const gate = $("#name-gate");
  if (open) showGateEl(gate);
  else hideGateEl(gate);
  syncInert();
}

function requireName() {
  const has = Boolean(store.name);
  setGate(!has);
  if (has) {
    $("#name-btn").textContent = store.name;
  } else {
    $("#name-input").focus();
  }
  return has;
}

$("#name-form").addEventListener("submit", (e) => {
  e.preventDefault();
  const name = $("#name-input").value.trim();
  if (!name) {
    toast("name must not be empty");
    return;
  }
  if ([...name].length > 32) { // count chars like the server (validate::MAX_NAME_LEN), not UTF-16 units
    toast("name must be at most 32 characters");
    return;
  }
  const renaming = Boolean(store.name);
  store.name = name;
  setGate(false);
  $("#name-btn").textContent = name;
  (renaming ? $("#name-btn") : $("#msg-input")).focus();
  connectEvents();
  refreshState();
});

function closeNameGate() {
  setGate(false);
  $("#name-btn").focus();
}

$("#name-btn").addEventListener("click", () => {
  $("#name-input").value = store.name;
  setGate(true);
  $("#name-input").focus();
});
$("#name-gate").addEventListener("click", (e) => {
  if (e.target === e.currentTarget && store.name) closeNameGate(); // first visit is mandatory; renaming is dismissible
});

/* ---------- rendering ---------- */
function authorColor(name) {
  let h = 0;
  for (let i = 0; i < name.length; i++) h = (h * 31 + name.charCodeAt(i)) % 360;
  return `hsl(${h} 65% 70%)`;
}

function fmtTime(ts) {
  const d = new Date(ts * 1000);
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${hh}:${mm}`;
}

function nearBottom() {
  const el = $("#messages");
  return el.scrollHeight - el.scrollTop - el.clientHeight < 80;
}

const renderedMessageIds = new Set();

function appendMessage(m) {
  if (renderedMessageIds.has(m.id)) return; // SSE and /api/state can deliver the same message
  renderedMessageIds.add(m.id);
  const box = $("#messages");
  const stick = nearBottom();
  const el = document.createElement("div");
  el.dataset.id = String(m.id);
  const body = document.createElement("div");
  body.className = "msg-body";
  body.textContent = m.text;

  if (m.kind === "system") {
    el.className = "msg system";
    el.appendChild(body);
  } else {
    el.className = "msg" + (m.author === store.name ? " own" : "");
    const head = document.createElement("div");
    head.className = "msg-head";
    const author = document.createElement("span");
    author.className = "msg-author";
    author.style.color = authorColor(m.author);
    author.textContent = m.author;
    const time = document.createElement("span");
    time.className = "msg-time";
    time.textContent = fmtTime(m.ts);
    head.append(author, time);

    el.append(head);
    if (m.text) el.appendChild(body);
    if (m.image) {
      const link = document.createElement("a");
      link.className = "msg-image-link";
      link.href = `/api/images/${m.id}`;
      link.target = "_blank";
      link.rel = "noopener";
      const img = document.createElement("img");
      img.className = "msg-image";
      img.src = `/api/images/${m.id}`;
      img.alt = m.text || `image attached by ${m.author}`;
      img.loading = "lazy";
      link.appendChild(img);
      el.appendChild(link);
    }
  }
  box.appendChild(el);
  $("#messages-empty").hidden = true;
  if (stick) box.scrollTop = box.scrollHeight;
}

// SSE events invalidate pending state snapshots so stale users cannot overwrite them.
let usersRequest = 0;
let lastUsersKey = null;
function renderUsers(users) {
  // skip no-op rebuilds so the pop-in animation doesn't replay on every users event
  const key = store.name + "\n" + users.slice().sort().join("\n");
  if (key === lastUsersKey) return;
  lastUsersKey = key;
  const list = $("#user-list");
  list.textContent = "";
  for (const name of users) {
    const li = document.createElement("li");
    li.textContent = name;
    if (name === store.name) li.style.borderColor = "var(--cyan-dim)";
    list.appendChild(li);
  }
  $("#user-count").textContent = String(users.length);
}

function voteCounts(poll) {
  const counts = new Array(poll.options.length).fill(0);
  for (const v of poll.votes) counts[v.option_index] = (counts[v.option_index] || 0) + 1;
  return counts;
}

function renderPoll(poll) {
  polls.set(poll.id, poll);
  $("#polls-empty").hidden = polls.size > 0;
  const list = $("#poll-list");
  let card = list.querySelector(`[data-poll-id="${poll.id}"]`);
  if (!card) {
    card = document.createElement("div");
    card.className = "poll-card";
    card.dataset.pollId = String(poll.id);
    list.appendChild(card);
  }
  card.textContent = "";

  const title = document.createElement("div");
  title.className = "poll-title";
  title.textContent = poll.title;
  card.appendChild(title);

  const meta = document.createElement("div");
  meta.className = "poll-meta";
  meta.textContent = `by ${poll.author} · ${poll.votes.length} vote${poll.votes.length === 1 ? "" : "s"}${poll.multi ? " · multi" : ""}${poll.closed ? " · closed" : ""}`;
  card.appendChild(meta);

  const counts = voteCounts(poll);
  const total = poll.votes.length;
  const myVotes = poll.votes.filter((v) => v.author === store.name).map((v) => v.option_index);

  poll.options.forEach((label, i) => {
    const wrap = document.createElement("div");
    wrap.className = "poll-option";
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "poll-option-btn" + (myVotes.includes(i) ? " voted" : "");
    btn.disabled = poll.closed;
    btn.addEventListener("click", () => vote(poll.id, i));

    const fill = document.createElement("span");
    fill.className = "poll-option-fill";
    const pct = total > 0 ? Math.round((counts[i] / total) * 100) : 0;
    fill.style.setProperty("--fill", String(pct / 100)); // CSS scales the fill via transform: scaleX(var(--fill))

    const row = document.createElement("span");
    row.className = "poll-option-label";
    const text = document.createElement("span");
    text.textContent = label;
    const pctEl = document.createElement("span");
    pctEl.className = "pct";
    pctEl.textContent = `${counts[i]} · ${pct}%`;
    row.append(text, pctEl);
    btn.append(fill, row);
    wrap.appendChild(btn);

    const voters = poll.votes.filter((v) => v.option_index === i).map((v) => v.author);
    if (voters.length > 0) {
      const v = document.createElement("div");
      v.className = "poll-voters";
      v.textContent = voters.join(", ");
      wrap.appendChild(v);
    }
    card.appendChild(wrap);
  });

  // anyone can append a free-text option while the poll is open (ordering use case)
  if (!poll.closed) {
    const add = document.createElement("div");
    add.className = "poll-add-option";
    const input = document.createElement("input");
    input.type = "text";
    input.maxLength = 100;
    input.placeholder = "add an option…";
    input.setAttribute("aria-label", "add an option to this poll");
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "btn small ghost";
    btn.textContent = "+ add";
    const submit = () => addOption(poll.id, input);
    btn.addEventListener("click", submit);
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        submit();
      }
    });
    add.append(input, btn);
    card.appendChild(add);
  }

  if (poll.author === store.name) {
    const actions = document.createElement("div");
    actions.className = "poll-actions";
    if (!poll.closed) {
      const closeBtn = document.createElement("button");
      closeBtn.type = "button";
      closeBtn.className = "btn small";
      closeBtn.textContent = "close";
      closeBtn.addEventListener("click", () => closePoll(poll.id));
      actions.appendChild(closeBtn);
    } else {
      const tag = document.createElement("span");
      tag.className = "poll-closed-tag";
      tag.textContent = "closed";
      actions.appendChild(tag);
    }
    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.className = "btn small danger";
    delBtn.textContent = "delete";
    delBtn.addEventListener("click", () => deletePoll(poll.id));
    actions.appendChild(delBtn);
    card.appendChild(actions);
  }
}

function removePoll(id) {
  polls.delete(id);
  $("#polls-empty").hidden = polls.size > 0;
  const card = document.querySelector(`[data-poll-id="${id}"]`);
  if (card) {
    card.classList.add("leaving");
    setTimeout(() => card.remove(), 180); // matches .poll-card.leaving in style.css
  }
}

function renderAllPolls(list) {
  $("#poll-list").textContent = "";
  polls.clear();
  for (const p of list) renderPoll(p);
  $("#polls-empty").hidden = polls.size > 0;
}

/* ---------- actions ---------- */
// ammo counter: live message budget readout (decorative, aria-hidden; maxlength enforces the limit)
const msgInput = $("#msg-input");
const msgCount = $("#msg-count");
function updateAmmo() {
  msgCount.textContent = `${msgInput.value.length} / 2000`;
}
msgInput.addEventListener("input", updateAmmo);

/* ---------- composer: image attachment ---------- */
const MAX_IMAGE_BYTES = 10 * 1024 * 1024; // mirrors server limit images::MAX_IMAGE_BYTES
const IMAGE_TYPES = new Set(["image/png", "image/jpeg", "image/gif", "image/webp"]);
const composer = $("#composer");
const attachBtn = $("#attach-btn");
const imageInput = $("#image-input");
const attachment = $("#composer-attachment");
const previewImg = $("#composer-preview");
const removeBtn = $("#image-remove-btn");
const progressEl = $("#composer-progress");
const sendBtn = composer.querySelector('button[type="submit"]');
let pendingImage = null; // { file, url }
let imageUploading = false;
let imagePickSeq = 0;

function syncComposerControls() {
  sendBtn.disabled = imageUploading;
  attachBtn.disabled = imageUploading;
  removeBtn.disabled = imageUploading;
}

function clearPendingImage() {
  if (pendingImage) URL.revokeObjectURL(pendingImage.url);
  pendingImage = null;
  imagePickSeq += 1; // discard an in-flight preview decode check
  previewImg.removeAttribute("src");
  attachment.hidden = true;
  progressEl.hidden = true;
  progressEl.value = 0;
}

async function acceptImageFiles(files) {
  if (imageUploading) return;
  const list = Array.from(files || []);
  if (list.length === 0) return;
  if (list.length > 1) {
    toast("one image per message");
    return;
  }
  const file = list[0];
  if (!IMAGE_TYPES.has(file.type)) {
    toast("only png, jpeg, gif, and webp images are allowed");
    return;
  }
  if (file.size > MAX_IMAGE_BYTES) {
    toast("image must be at most 10 MiB");
    return;
  }
  const seq = ++imagePickSeq;
  const url = URL.createObjectURL(file);
  const decodable = await new Promise((resolve) => {
    const probe = new Image();
    probe.onload = () => resolve(true);
    probe.onerror = () => resolve(false);
    probe.src = url;
  });
  if (seq !== imagePickSeq || imageUploading) {
    URL.revokeObjectURL(url);
    return;
  }
  if (!decodable) {
    URL.revokeObjectURL(url);
    toast("could not read that image");
    return;
  }
  if (pendingImage) URL.revokeObjectURL(pendingImage.url);
  pendingImage = { file, url };
  previewImg.src = url;
  attachment.hidden = false;
  progressEl.hidden = true;
  progressEl.value = 0;
}

function uploadImageMessage(file, caption, onProgress) {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    const query = new URLSearchParams({ author: store.name, caption });
    xhr.open("POST", `/api/images?${query}`);
    xhr.setRequestHeader("Content-Type", "application/octet-stream");
    xhr.upload.addEventListener("progress", (event) => {
      if (event.lengthComputable && event.total > 0) {
        onProgress(Math.round((event.loaded / event.total) * 100));
      }
    });
    xhr.addEventListener("load", () => {
      if (xhr.status >= 200 && xhr.status < 300) {
        try {
          resolve(JSON.parse(xhr.responseText));
        } catch {
          reject(new Error("invalid server response"));
        }
        return;
      }
      reject(uploadError(xhr));
    });
    xhr.addEventListener("error", () => reject(new Error("network error during upload")));
    xhr.addEventListener("abort", () => reject(new Error("upload aborted")));
    xhr.send(file);
  });
}

attachBtn.addEventListener("click", () => imageInput.click());
imageInput.addEventListener("change", (event) => {
  const input = event.target;
  const selected = Array.from(input.files || []);
  input.value = "";
  acceptImageFiles(selected);
});
removeBtn.addEventListener("click", () => {
  if (imageUploading) return;
  clearPendingImage();
  attachBtn.focus();
});
composer.addEventListener("paste", (event) => {
  const clipboard = event.clipboardData;
  if (!clipboard) return;
  const files = [];
  for (const item of clipboard.items || []) {
    if (item.kind === "file") {
      const file = item.getAsFile();
      if (file) files.push(file);
    }
  }
  if (files.length === 0 && clipboard.files) files.push(...clipboard.files);
  if (files.length === 0) return;
  event.preventDefault();
  acceptImageFiles(files);
});
const chatView = $("#chat-view");
const dragHasFiles = (event) => Array.from(event.dataTransfer?.types || []).includes("Files");
chatView.addEventListener("dragover", (event) => {
  if (!dragHasFiles(event)) return;
  event.preventDefault();
  event.dataTransfer.dropEffect = "copy";
  chatView.classList.add("drag-over");
});
chatView.addEventListener("dragleave", (event) => {
  if (!chatView.contains(event.relatedTarget)) chatView.classList.remove("drag-over");
});
chatView.addEventListener("drop", (event) => {
  if (!dragHasFiles(event)) return;
  event.preventDefault();
  chatView.classList.remove("drag-over");
  acceptImageFiles(event.dataTransfer.files);
});

composer.addEventListener("submit", async (e) => {
  e.preventDefault();
  if (imageUploading) return;
  const input = $("#msg-input");
  const text = input.value.trim();
  if (!pendingImage && !text) return;
  if (!pendingImage) {
    try {
      // render the POST response immediately; the SSE echo is deduped by message id
      const msg = await postJson("/api/messages", { author: store.name, text });
      appendMessage(msg);
      input.value = "";
      updateAmmo();
      input.focus();
    } catch (err) {
      toast(err.message);
    }
    return;
  }
  const file = pendingImage.file;
  imageUploading = true;
  progressEl.hidden = false;
  progressEl.value = 0;
  syncComposerControls();
  try {
    const msg = await uploadImageMessage(file, text, (pct) => {
      progressEl.value = pct;
    });
    appendMessage(msg);
    clearPendingImage();
    input.value = "";
    updateAmmo();
    input.focus();
  } catch (err) {
    toast(err.message); // keep the pending image and caption so nothing is lost
  } finally {
    imageUploading = false;
    progressEl.hidden = true;
    syncComposerControls();
  }
});

async function vote(pollId, optionIndex) {
  try {
    const poll = await postJson(`/api/polls/${pollId}/vote`, { author: store.name, option_index: optionIndex });
    renderPoll(poll);
  } catch (err) {
    toast(err.message);
  }
}

async function addOption(pollId, input) {
  const option = input.value.trim();
  if (!option) return;
  try {
    const poll = await postJson(`/api/polls/${pollId}/options`, { option });
    renderPoll(poll);
  } catch (err) {
    toast(err.message);
  }
}

async function closePoll(pollId) {
  try {
    const poll = await postJson(`/api/polls/${pollId}/close`, { author: store.name });
    renderPoll(poll);
  } catch (err) {
    toast(err.message);
  }
}

async function deletePoll(pollId) {
  try {
    await api(`/api/polls/${pollId}?author=${encodeURIComponent(store.name)}`, { method: "DELETE" });
    removePoll(pollId);
  } catch (err) {
    toast(err.message);
  }
}

/* ---------- poll form (modal) ---------- */
const MAX_OPTIONS = 10; // mirrors the server limit validate::MAX_OPTIONS

function syncOptionRows() {
  const rows = Array.from($("#poll-options").children);
  rows.forEach((row, index) => {
    const label = `option ${index + 1}`;
    const input = row.querySelector("input");
    input.placeholder = label;
    input.setAttribute("aria-label", label);
  });
  $("#add-option").disabled = rows.length >= MAX_OPTIONS;
}

function addOptionRow(value = "") {
  const box = $("#poll-options");
  if (box.children.length >= MAX_OPTIONS) return;
  const row = document.createElement("div");
  row.className = "poll-option-row";
  const input = document.createElement("input");
  input.type = "text";
  input.maxLength = 100;
  input.value = value;
  const rm = document.createElement("button");
  rm.type = "button";
  rm.className = "btn small ghost remove-option";
  rm.setAttribute("aria-label", "remove option");
  const x = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  x.setAttribute("viewBox", "0 0 10 10");
  x.setAttribute("width", "10");
  x.setAttribute("height", "10");
  x.setAttribute("aria-hidden", "true");
  const xPath = document.createElementNS("http://www.w3.org/2000/svg", "path");
  xPath.setAttribute("d", "M1.5 1.5l7 7m0-7l-7 7");
  xPath.setAttribute("fill", "none");
  xPath.setAttribute("stroke", "currentColor");
  xPath.setAttribute("stroke-width", "1.6");
  xPath.setAttribute("stroke-linecap", "round");
  x.appendChild(xPath);
  rm.appendChild(x);
  rm.addEventListener("click", () => {
    if (box.children.length <= 2) return;
    row.remove();
    syncOptionRows();
    box.querySelector(".remove-option").focus();
  });
  row.append(input, rm);
  box.appendChild(row);
  syncOptionRows();
  input.focus();
}

function resetPollForm() {
  $("#poll-title").value = "";
  $("#poll-options").textContent = "";
  $("#poll-multi").checked = false;
  addOptionRow();
  addOptionRow();
}

function openPollModal() {
  resetPollForm();
  showGateEl($("#poll-modal"));
  syncInert();
  $("#poll-title").focus();
}

function closePollModal() {
  hideGateEl($("#poll-modal"));
  syncInert();
  $("#new-poll-btn").focus();
}

$("#new-poll-btn").addEventListener("click", openPollModal);
$("#poll-modal-close").addEventListener("click", closePollModal);
$("#poll-modal").addEventListener("click", (e) => {
  if (e.target === e.currentTarget) closePollModal(); // backdrop click
});
document.addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  if (gateOpen($("#poll-modal"))) closePollModal();
  else if (gateOpen($("#name-gate")) && store.name) closeNameGate();
});

$("#add-option").addEventListener("click", () => addOptionRow());

$("#poll-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const title = $("#poll-title").value.trim();
  const options = Array.from(document.querySelectorAll("#poll-options input")).map((i) => i.value.trim()).filter(Boolean);
  try {
    await postJson("/api/polls", { author: store.name, title, options, multi: $("#poll-multi").checked });
    closePollModal(); // resetPollForm on next open clears the fields
  } catch (err) {
    toast(err.message); // keep the modal open so nothing is lost
  }
});

/* ---------- files ---------- */
let filesEnabled = false;
let currentView = "chat";
let currentFilePath = "";
let filesRequest = 0;
let uploadQueueRunning = false;

function setView(view) {
  if (view === "files" && !filesEnabled) view = "chat";
  const changed = view !== currentView;
  currentView = view;
  const files = view === "files";
  document.body.dataset.view = view;
  $("#chat-view").hidden = files;
  $("#chat-side").hidden = files;
  $("#files-panel").hidden = !files;
  if (files) {
    $("#view-chat-btn").removeAttribute("aria-current");
    $("#view-files-btn").setAttribute("aria-current", "page");
    refreshFiles();
  } else {
    $("#view-chat-btn").setAttribute("aria-current", "page");
    $("#view-files-btn").removeAttribute("aria-current");
  }
  if (changed) $(".layout").scrollTop = 0;
}

$("#view-chat-btn").addEventListener("click", () => setView("chat"));
$("#view-files-btn").addEventListener("click", () => setView("files"));

function setFilesStatus(message) {
  const status = $("#files-status");
  status.textContent = message;
  status.hidden = !message;
}

function syncFilesPanel(enabled) {
  filesEnabled = enabled;
  $("#view-nav").hidden = !enabled;
  if (!enabled) {
    currentFilePath = "";
    filesRequest += 1;
    $("#file-list").textContent = "";
    $("#files-breadcrumbs").textContent = "";
    $("#files-progress").textContent = "";
    setFilesStatus("");
  }
  setView(currentView);
}

async function refreshFiles() {
  if (!filesEnabled) return;
  const request = ++filesRequest;
  if ($("#file-list").children.length === 0) setFilesStatus("loading…");
  try {
    const listing = await api(`/api/files?path=${encodeURIComponent(currentFilePath)}`);
    if (request !== filesRequest) return;
    renderFileListing(listing);
  } catch (err) {
    if (request !== filesRequest) return;
    $("#file-list").textContent = "";
    setFilesStatus(`could not load files: ${err.message}`);
    toast(err.message);
  }
}

function navigateFiles(path) {
  const keepFocus = $("#files-panel").contains(document.activeElement);
  currentFilePath = path;
  refreshFiles().then(() => {
    if (!keepFocus || currentFilePath !== path) return;
    const crumbs = Array.from(document.querySelectorAll("#files-breadcrumbs .file-breadcrumb:not(:disabled)"));
    const target = $("#file-list .file-link") || crumbs.pop() || $("#files-refresh");
    target.focus();
  });
}

function renderBreadcrumbs(path) {
  const nav = $("#files-breadcrumbs");
  nav.textContent = "";
  const addCrumb = (label, target, current) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "file-breadcrumb";
    button.textContent = label;
    if (current) {
      button.disabled = true;
      button.setAttribute("aria-current", "page");
    } else {
      button.addEventListener("click", () => navigateFiles(target));
    }
    nav.appendChild(button);
  };
  addCrumb("/", "", path === "");
  let accumulated = "";
  path.split("/").filter(Boolean).forEach((part, index) => {
    accumulated = accumulated ? `${accumulated}/${part}` : part;
    if (index > 0) {
      const separator = document.createElement("span");
      separator.className = "file-breadcrumb-separator";
      separator.textContent = "/";
      nav.appendChild(separator);
    }
    addCrumb(part, accumulated, accumulated === path);
  });
}

function formatBytes(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = bytes;
  let unit = "B";
  for (const next of units) {
    if (value < 1024) break;
    value /= 1024;
    unit = next;
  }
  return `${value.toFixed(value >= 10 ? 0 : 1)} ${unit}`;
}

function renderFileListing(listing) {
  currentFilePath = listing.path;
  renderBreadcrumbs(listing.path);
  const list = $("#file-list");
  list.textContent = "";
  for (const dir of listing.dirs) {
    const row = document.createElement("li");
    row.className = "file-row";
    const button = document.createElement("button");
    button.type = "button";
    button.className = "file-link folder";
    const name = document.createElement("span");
    name.className = "file-name";
    name.textContent = `${dir.name}/`;
    button.appendChild(name);
    button.addEventListener("click", () => navigateFiles(dir.path));
    row.appendChild(button);
    list.appendChild(row);
  }
  for (const file of listing.files) {
    const row = document.createElement("li");
    row.className = "file-row";
    const link = document.createElement("a");
    link.className = "file-link";
    link.href = `/api/files/download?path=${encodeURIComponent(file.path)}`;
    link.setAttribute("download", "");
    const name = document.createElement("span");
    name.className = "file-name";
    name.textContent = file.name;
    const size = document.createElement("span");
    size.className = "file-size";
    size.textContent = formatBytes(file.size);
    link.append(name, size);
    row.appendChild(link);
    list.appendChild(row);
  }
  if (listing.dirs.length + listing.files.length === 0) {
    setFilesStatus(listing.path ? "this folder is empty" : "no files yet — upload to /");
  } else {
    setFilesStatus("");
  }
}

function addProgressRow(file) {
  const row = document.createElement("div");
  row.className = "file-progress-row";
  const name = document.createElement("span");
  name.className = "file-progress-name";
  name.textContent = file.name;
  const status = document.createElement("span");
  status.className = "file-progress-status";
  status.textContent = "waiting";
  const progress = document.createElement("progress");
  progress.max = 100;
  progress.value = 0;
  progress.setAttribute("aria-label", `upload progress for ${file.name}`);
  row.append(name, status, progress);
  $("#files-progress").appendChild(row);
  return { row, status, progress };
}

function uploadError(xhr) {
  let message = `upload failed (${xhr.status})`;
  try {
    const data = JSON.parse(xhr.responseText);
    if (data && data.error) message = data.error;
  } catch {
    // keep the status-based message when the response is not JSON
  }
  return new Error(message);
}

function failUpload(ui, error) {
  ui.status.textContent = error.message;
  ui.row.classList.add("error");
  ui.progress.hidden = true;
}

function uploadFile(file, ui) {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open("POST", `/api/files?name=${encodeURIComponent(file.name)}`);
    xhr.setRequestHeader("Content-Type", "application/octet-stream");
    xhr.upload.addEventListener("progress", (event) => {
      if (event.lengthComputable && event.total > 0) {
        ui.progress.value = Math.round((event.loaded / event.total) * 100);
      }
    });
    xhr.addEventListener("load", () => {
      if (xhr.status >= 200 && xhr.status < 300) {
        ui.progress.value = 100;
        ui.status.textContent = "done";
        ui.row.classList.add("done");
        resolve();
        return;
      }
      const error = uploadError(xhr);
      failUpload(ui, error);
      reject(error);
    });
    xhr.addEventListener("error", () => {
      const error = new Error("network error during upload");
      failUpload(ui, error);
      reject(error);
    });
    xhr.addEventListener("abort", () => {
      const error = new Error("upload aborted");
      failUpload(ui, error);
      reject(error);
    });
    xhr.send(file);
  });
}

$("#file-upload-btn").addEventListener("click", () => $("#file-input").click());
$("#files-refresh").addEventListener("click", refreshFiles);
$("#file-input").addEventListener("change", async (event) => {
  const input = event.target;
  const selected = Array.from(input.files || []);
  input.value = "";
  if (selected.length === 0 || uploadQueueRunning) return;
  uploadQueueRunning = true;
  const button = $("#file-upload-btn");
  button.disabled = true;
  $("#files-progress").textContent = "";
  try {
    const rows = selected.map((file) => addProgressRow(file));
    for (let index = 0; index < selected.length; index += 1) {
      const file = selected[index];
      button.textContent = `uploading ${index + 1}/${selected.length}`;
      const ui = rows[index];
      ui.status.textContent = "uploading";
      try {
        await uploadFile(file, ui);
      } catch (err) {
        toast(err.message);
      }
    }
  } finally {
    uploadQueueRunning = false;
    button.disabled = false;
    button.textContent = "upload to /";
    refreshFiles();
  }
});

/* ---------- state + sse ---------- */
async function refreshState() {
  const request = ++usersRequest;
  try {
    const state = await api("/api/state");
    // dedup by id in appendMessage makes re-rendering safe alongside live SSE
    for (const m of state.messages) appendMessage(m);
    $("#messages-empty").hidden = renderedMessageIds.size > 0;
    const box = $("#messages");
    box.scrollTop = box.scrollHeight;
    renderAllPolls(state.polls);
    if (request === usersRequest) renderUsers(state.users);
    syncFilesPanel(Boolean(state.files_enabled));
  } catch (err) {
    toast(err.message);
  }
}

function connectEvents() {
  if (es) es.close();
  const url = `/api/events?session=${encodeURIComponent(store.session)}&name=${encodeURIComponent(store.name)}`;
  es = new EventSource(url);
  es.addEventListener("message", (ev) => appendMessage(JSON.parse(ev.data)));
  es.addEventListener("poll", (ev) => renderPoll(JSON.parse(ev.data)));
  es.addEventListener("poll_deleted", (ev) => removePoll(JSON.parse(ev.data).id));
  es.addEventListener("users", (ev) => {
    usersRequest += 1;
    renderUsers(JSON.parse(ev.data));
  });
  es.addEventListener("files", () => refreshFiles());
}

/* ---------- boot ---------- */
if (requireName()) {
  connectEvents();
  refreshState();
}
