// Each language has its pages (Portuguese in pt/). A first visit goes to
// the browser's language; a choice (the link at the top) is kept.
(() => {
  const here = document.documentElement.lang === "en" ? "en" : "pt";
  let want = new URLSearchParams(location.search).get("lang");
  try {
    want ||= localStorage.getItem("lang");
    addEventListener("click", (e) => {
      const a = e.target.closest && e.target.closest("a[data-lang]");
      if (a) localStorage.setItem("lang", a.dataset.lang);
    });
  } catch { /* no storage: the browser's language each time */ }
  want ||= here === "pt" ? "pt" : (navigator.language || "").toLowerCase().startsWith("pt") ? "pt" : "en";
  if (want === here || (want !== "en" && want !== "pt") || !location.protocol.startsWith("http")) return;
  const file = location.pathname.split("/").pop();
  location.replace((here === "en" ? "pt/" : "../") + file + location.hash);
})();
