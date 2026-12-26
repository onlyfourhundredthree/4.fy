// Opens Fourify at the invite in the link: https://jam.4cord.com/#<code>. The code stays after
// the '#', so it never reaches the server. A link with the code as its path works too: Vercel
// serves this page for it (vercel.json).
(() => {
  const turkish = (navigator.language || "").toLowerCase().startsWith("tr");
  const t = turkish
    ? {
        lang: "tr",
        title: "Fourify Jam'e davet",
        lead: "Biri sizi Fourify'da birlikte dinlemeye çağırıyor.",
        none: "Fourify ile birlikte dinleyin. Davet linki bu adresle başlar.",
        bad: "Bu linkteki davet kodu eksik ya da hatalı. Linkin tamamını kopyalayın.",
        open: "Fourify'da aç",
        copy: "Kodu kopyala",
        copied: "Kopyalandı",
        help: "Fourify açılmazsa: Fourify'da Cihazlar'ı açın, kodu Jam kartına yapıştırın ve Katıl'a basın.",
        get: "Fourify'ı indir",
      }
    : {
        lang: "en",
        title: "An invite to a Fourify Jam",
        lead: "Someone wants you to listen along on Fourify.",
        none: "Listen together on Fourify. Invite links start with this address.",
        bad: "The invite code in this link is cut off or wrong. Copy the whole link.",
        open: "Open in Fourify",
        copy: "Copy code",
        copied: "Copied",
        help: "If Fourify doesn't open: open Devices in Fourify, paste the code on the Jam card and press Join.",
        get: "Get Fourify",
      };
  const $ = (id) => document.getElementById(id);
  document.documentElement.lang = t.lang;
  $("get").textContent = t.get;

  let raw = location.hash.slice(1) || location.pathname.slice(1);
  try {
    raw = decodeURIComponent(raw);
  } catch {
    raw = "";
  }
  const code = raw.replace(/[\s/]+/g, "").toLowerCase();
  // The key of the host's Jam in base32, or the long form of it.
  const valid = /^[a-z2-7]{52}$/.test(code) || /^[0-9a-f]{64}$/.test(code);
  if (!valid) {
    $("lead").textContent = code ? t.bad : t.none;
    return;
  }
  const link = "fourify://jam/" + code;
  document.title = t.title;
  $("title").textContent = t.title;
  $("lead").textContent = t.lead;
  $("code").textContent = code;
  $("help").textContent = t.help;
  const open = $("open");
  open.textContent = t.open;
  open.href = link;
  const copy = $("copy");
  copy.textContent = t.copy;
  copy.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(code);
      copy.textContent = t.copied;
      setTimeout(() => (copy.textContent = t.copy), 1500);
    } catch {
      getSelection().selectAllChildren($("code"));
    }
  });
  $("invite").hidden = false;
  // Once, on its own. The browser asks before it opens Fourify; the button does it again.
  location.href = link;
})();
