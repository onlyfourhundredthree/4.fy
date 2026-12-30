// Opens Fourify at the invite in the link: https://jam.4cord.com/#<code>. The code stays after
// the '#', so it never reaches the server. A link with the code as its path works too: Vercel
// serves this page for it (vercel.json).
//
// A link to compare stats, https://jam.4cord.com/#vs.<id>.<key>, opens Fourify at it the same
// way. Its key only ever is after the '#'; see crates/rustify/src/compare.rs.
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
        vsTitle: "Fourify'da karşılaştır",
        vsLead: "Biri dinlediklerini sizinkilerle karşılaştırmak istiyor.",
        vsOpen: "Fourify'da karşılaştır",
        vsCopy: "Linki kopyala",
        vsHelp: "Fourify açılmazsa: linki kopyalayın, Fourify'da İstatistikler sayfasının altındaki karşılaştırma alanına yapıştırın.",
        vsBad: "Bu karşılaştırma linki eksik ya da hatalı. Linkin tamamını kopyalayın.",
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
        vsTitle: "Compare on Fourify",
        vsLead: "Someone wants to compare what they listen to with what you do.",
        vsOpen: "Compare in Fourify",
        vsCopy: "Copy link",
        vsHelp: "If Fourify doesn't open: copy the link and paste it in the compare field at the bottom of Stats in Fourify.",
        vsBad: "This comparison link is cut off or wrong. Copy the whole link.",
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
  raw = raw.replace(/[\s/]+/g, "");
  // A comparison: its id and key are base64url, where the case of each letter counts.
  const vs = /^vs\.([A-Za-z0-9_-]{16})\.([A-Za-z0-9_-]{43})$/i.exec(raw);
  const code = raw.toLowerCase();
  // The key of the host's Jam in base32, or the long form of it.
  const valid = /^[a-z2-7]{52}$/.test(code) || /^[0-9a-f]{64}$/.test(code);
  if (!vs && !valid) {
    $("lead").textContent = code.startsWith("vs.") ? t.vsBad : code ? t.bad : t.none;
    return;
  }
  const link = vs ? `fourify://compare/${vs[1]}.${vs[2]}` : "fourify://jam/" + code;
  const title = vs ? t.vsTitle : t.title;
  document.title = title;
  $("title").textContent = title;
  $("lead").textContent = vs ? t.vsLead : t.lead;
  $("help").textContent = vs ? t.vsHelp : t.help;
  const open = $("open");
  open.textContent = vs ? t.vsOpen : t.open;
  open.href = link;
  // An invite shows its code, which goes in the field of the Jam card. A comparison has nothing
  // to read in it.
  const shown = vs ? `https://jam.4cord.com/#vs.${vs[1]}.${vs[2]}` : code;
  if (vs) {
    $("code").hidden = true;
  } else {
    $("code").textContent = code;
  }
  const copy = $("copy");
  const label = vs ? t.vsCopy : t.copy;
  copy.textContent = label;
  copy.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(shown);
      copy.textContent = t.copied;
      setTimeout(() => (copy.textContent = label), 1500);
    } catch {
      if (!vs) getSelection().selectAllChildren($("code"));
    }
  });
  $("invite").hidden = false;
  // Once, on its own. The browser asks before it opens Fourify; the button does it again.
  location.href = link;
})();
