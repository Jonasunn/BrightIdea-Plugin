// BrightIdea – download page (after ReelNotes' page): language (Icelandic by default), the
// visitor's computer, and the newest release with its installers from GitHub.
(function () {
  "use strict";
  var root = document.documentElement;
  var REPO = "Jonasunn/BrightIdea-updates";

  // ---- language: ?lang=en in the address, then the last choice, else Icelandic
  function setLang(l) {
    if (l !== "en") l = "is";
    root.setAttribute("data-lang", l);
    root.lang = l;
    try { localStorage.setItem("bi-lang", l); } catch (e) {}
    document.querySelectorAll("[data-set-lang]").forEach(function (b) {
      b.setAttribute("aria-pressed", b.getAttribute("data-set-lang") === l ? "true" : "false");
    });
    document.title = l === "is"
      ? "BrightIdea – BrightSign skjáirnir þínir á einum stað. Windows og Mac."
      : "BrightIdea – All your BrightSign screens in one place. Windows & Mac.";
    markYours();
  }
  var fromUrl = new URLSearchParams(location.search).get("lang");
  var saved = null;
  try { saved = localStorage.getItem("bi-lang"); } catch (e) {}
  document.querySelectorAll("[data-set-lang]").forEach(function (b) {
    b.addEventListener("click", function () { setLang(b.getAttribute("data-set-lang")); });
  });

  // ---- the visitor's computer: the main button downloads the right installer
  var ua = navigator.userAgent || "";
  var os = /Mac|iPhone|iPad/.test(ua) ? "mac" : /Windows/.test(ua) ? "windows" : null;
  var urls = {};
  var labels = {
    en: { windows: "Download for Windows", mac: "Download for Mac", yours: "Your computer" },
    is: { windows: "Sækja fyrir Windows", mac: "Sækja fyrir Mac", yours: "Þín tölva" }
  };
  function markYours() {
    var l = root.getAttribute("data-lang") === "en" ? "en" : "is";
    if (!os) return;
    var hero = document.getElementById("hero-download");
    if (hero) {
      if (urls[os]) hero.href = urls[os];
      hero.querySelectorAll(".os-label").forEach(function (s) {
        s.textContent = labels[s.getAttribute("lang")][os];
      });
    }
    document.querySelectorAll(".platform").forEach(function (p) {
      var mine = p.getAttribute("data-os") === os;
      p.classList.toggle("recommended", mine);
      var n = p.querySelector(".n");
      if (n) n.setAttribute("data-yours", labels[l].yours);
    });
  }
  setLang(fromUrl || saved || "is");

  // ---- the newest release, its installers and their sizes (nothing changes if GitHub can't be reached)
  function kind(name) {
    var n = name.toLowerCase();
    if (n.endsWith(".exe")) return "windows";
    if (n.endsWith(".dmg")) return "mac";
    return null;
  }
  fetch("https://api.github.com/repos/" + REPO + "/releases/latest", { headers: { Accept: "application/vnd.github+json" } })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (rel) {
      if (!rel || !rel.tag_name) return;
      document.querySelectorAll("[data-version]").forEach(function (e) { e.textContent = "· " + rel.tag_name; });
      (rel.assets || []).forEach(function (a) {
        var k = kind(a.name);
        if (!k) return;
        urls[k] = a.browser_download_url;
        document.querySelectorAll('[data-asset="' + k + '"]').forEach(function (e) { e.href = a.browser_download_url; });
        document.querySelectorAll('[data-size="' + k + '"]').forEach(function (e) { e.textContent = (a.size / 1e6).toFixed(0) + " MB"; });
      });
      ["windows", "mac"].forEach(function (k) {
        if (!urls[k]) {
          document.querySelectorAll('[data-size="' + k + '"]').forEach(function (e) {
            e.textContent = root.getAttribute("data-lang") === "en" ? "coming soon" : "væntanlegt";
          });
        }
      });
      var notes = document.querySelector("[data-notes]");
      if (notes && rel.body) {
        notes.textContent = rel.body.split("\n").filter(function (l) { return l.trim() !== ""; }).slice(0, 8).join("  ");
        notes.hidden = false;
      }
      markYours();
    })
    .catch(function () {});
})();
