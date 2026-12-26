# Fourify

403 Developer Team'in kişisel Spotify oynatıcısı. MIT lisanslı [Rustify](https://github.com/Davidonchik/rustify) projesine dayanır.

## Orijinalden farklar
- Görünen ad her yerde **Fourify**: pencere başlığı, tepsi, kurulum, Spotify Connect cihaz adı, çeviriler.
- Program dosyası `Fourify.exe`. Logolar `assets` klasöründe:
  - `fourify.ico`: exe simgesi (derlemede gömülür).
  - `fourify_logo_256.png`: pencere, görev çubuğu, tepsi, karşılama ekranı ve başlık şeridi (`chrome::app_icon`, `ui_kit::fourify_mark`); Discord kartındaki yedek resim de bu dosyanın GitHub adresi.
  - `fourify_logo.png`, `fourify_logo.svg`: büyük logo.
  - `logo_wordmark.png`, `fourify_wordmark.svg`: logo ve yanında "Fourify" yazısı (README başlığı).
  - Logoyu değiştirmek için dosyayı aynı adla değiştirip yeniden derlemek yeter.
- Uygulama Türkçe açılır (`i18n/tr_a.json`, `i18n/tr_b.json`). Diğer diller Ayarlar'dan seçilebilir.
  - Yeni metinler yalnızca Türkçe'ye çevrilir. Diğer dillerde eksik olanlar İngilizce görünür. Test (`every_language_has_translations`), diğer dillerdeki her metnin Türkçe'de de olmasına ve `{...}` yer tutucularının tutmasına bakar. Bir dilin eksikleri, Türkçe dosyalarda olup o dilin dosyalarında olmayan anahtarlardır.
- Yazar bilgisi her yerde **403 Developer Team**: Cargo, Windows dosya özellikleri, "Yüklü uygulamalar" kaydı, LICENSE. MIT gereği orijinal telif satırı LICENSE'ta duruyor.
- Veriler `%LOCALAPPDATA%\fourify` klasöründe tutulur. Orijinal Rustify ile ayar ya da oturum paylaşılmaz.
- **Otomatik güncelleme yalnızca bu repodan:** Uygulama `onlyfourhundredthree/4.fy` reposunun en son GitHub sürümüne bakar (`crates/rustify/src/updater.rs` içinde `RELEASES_API`).
- **Tema galerisi bu repodan:** Temalar sayfası `onlyfourhundredthree/4.fy` reposunun `theme-gallery` dalını okur. Bu dalı `.github/workflows/themes.yml` iş akışı `themes/` klasöründen üretir. Temaların yazarı `onlyfourhundredthree`.
- **Discord:** Varsayılan olarak her zamanki Spotify kartı gösterilir. "Fourify" seçilirse kart "Fourify dinliyor" olur: şarkı, sanatçı, albüm kapağı (üstüne gelince albüm adı) ve ilerleme çubuğu. Bunun için `crates/rustify-core/src/discord.rs` içindeki `DEFAULT_CLIENT_ID`, adı "Fourify" olan Discord uygulamasının kimliği olmalı. GitHub butonu yok.
  - Spotify kartı seçiliyken, Spotify'ın göremediği şarkıları (YouTube Music ve bilgisayardaki dosyalar) Fourify kendi kartıyla gösterir. Connect bu şarkıları Spotify'a bildirmez, bu yüzden Spotify kartı boş kalırdı (`connect::reported`). Spotify şarkısı gelince Fourify'ın kartı kalkar, Spotify'ınki geri gelir.
  - YouTube Music şarkısının kartında YT kapağı, music.youtube.com linki ve "YouTube Music'te çal" butonu olur. Kapaklar yalnızca `i.scdn.co`, `*.googleusercontent.com` ve `i.ytimg.com` adreslerinden alınır (`public_cover`).
  - **Bağlantı kopmasın diye:** Kart, Fourify bağlantıyı kapatınca silinir, Discord da yeniden bağlanmaya dakikada iki kez izin verir. Discord'un kayıtlarında bağlantı 26.12.2026'da 3 saatte dört kez kopup açılmıştı, bir keresinde kart 75 saniye yoktu. Önceden Discord 2 saniyede cevap vermeyince bağlantı kapatılıyordu (aynı kayıtlarda Discord'un 3 ve 28 saniyelik takılmaları da var). Ayrıca beklerken gelen ping'lere cevap verilmiyordu. Şimdi:
    - cevap 5 saniyede gelmezse etkinlik gönderilmiş sayılır, bağlantı kalır; geç gelen cevap atlanır (`ANSWER`);
    - beklerken gelen ping'e pong verilir, Discord bağlantıyı kapatırsa (op 2) yeniden bağlanılır (`pump`);
    - etkinlikler arasında en az 4 saniye olur, art arda gelenlerin sonuncusu gider (`SPACING`; Discord 20 saniyede 5 etkinlik gösterir);
    - Discord bir etkinliği reddederse kapaksız, linksiz ve albümsüz hâli gönderilir (`show`, `DiscordActivity::plain`). Böylece kartta önceki şarkı kalmaz.
    - Deneme: `cargo test -p rustify-core a_slow_or_busy_discord`.
  - **Her hesapta kart:** Yeni Discord uygulamasında açık her hesabın kendi bağlantı yolu olur (`discord-ipc-0`, `-1`, `-2`...). Önceden Fourify yalnız ilk açılanına bağlanıyordu, kart tek hesapta görünüyordu. Şimdi her yol için ayrı bağlantı var (`dispatch`, `work`), kart hepsine gider. Yollar 3 saniyede bir listelenir, açılmadan bakılır, böylece Discord'un yeni açtığı ya da numarasını değiştirdiği yollar da bulunur. Aynı hesap iki yolda görünürse (READY'deki kullanıcı kimliğiyle anlaşılır) kart bir kez gönderilir. Ayarlar'da kartın kaç hesapta göründüğü yazar (`DiscordPresence::accounts`).
  - **Discord kaydı:** Veri klasöründeki `discord.log` hangi yolun ve hesabın bağlandığını, bağlantının neden koptuğunu ve Discord'un neyi reddettiğini yazar. Şarkı adı, sanatçı, kullanıcı kimliği ya da adı yazmaz: hesaplar sırayla "account 1", "account 2" diye geçer, Discord'un ret mesajında gönderilen yazılar `…` olur. 256 KB'ı geçince `discord.log.1` olarak kenara alınır. Deneme: `cargo test -p rustify-core discord::`.
- **Spotify Connect ve YouTube Music her zaman açık:** Ayarlar'da açma/kapama anahtarları yok. Durumları, Connect'in gizli Spotify oturumu notu ve YouTube Music'in uyarısı Ayarlar'ın en altında, "Fourify hakkında" bölümünde yazar. Eski ayar dosyalarındaki `no_connect` ve `youtube_music` alanları okunmaz.
- **Canvas ve söz okunuşları kaldırıldı:** Kapak yerine Canvas videosu gösterilmez; çözücüsü (`rust_h264`, Windows'ta Media Foundation) da gitti. Sözlerde kanji üzerinde furigana ve Japonca/Korece/Çince'nin Latin harfleriyle okunuşu yok; sözlük verisi (IPADIC, Unihan) programdan çıktı. Eski ayar dosyalarındaki `canvas`, `no_furigana` ve `lyric_latin` alanları okunmaz.
- **RAM:** Bellekteki kapak önbelleği 32 MB / 64 resim (orijinali 64 MB / 96). Pencere tepsiye ya da simge durumuna küçültüldükten birkaç saniye sonra kullanılmayan bellek Windows'a geri verilir (`memory.rs`).
  - Önbellekteki şarkılar belleğe okunmaz, dosyadan çalınır (`rustify-player` `cached_decoder`; orijinali 64 MB'a kadar belleğe alıyordu). Ses çıkışının 2 saniyelik tamponu yavaş diske karşı yeter. Spotify dosyalarının başındaki metadata sayfası ve sonundaki fazla baytlar dosya yolunda da sorun çıkarmaz (`rustify-audio` testi `a_cached_vorbis_file_plays_like_the_same_file_in_memory`).
  - **GPU belleği:** Pencere 10 saniye gizli ya da simge durumunda kalınca kapaklar, kare çizim hedefleri (sahne, yarım çözünürlük, cam arka planları) ve pencerenin tamponları (1×1'e küçültülür) bırakılır (`rust-glass` `App::release_images`, `RELEASE_AFTER`; Fourify'da `Art::release`). Pencere açılınca ilk kare hepsini yeniden kurar. Kapaklar çoğunlukla diskten gelir; daha önce gösterilmiş oldukları için soluklaşmadan, duvar kâğıdı da geçiş yapmadan görünür. Bırakmadan sonra çalışma kümesi bir kez daha kırpılır (`memory::released`). GPU'da deneme: `cargo test -p rust-glass --lib a_frame_after_the_targets -- --ignored`.
  - **Ayar kaydı:** Şarkı çalarken `save()` birkaç saniyede bir çağrılır, çoğunlukla yalnızca çalma konumu değişmiştir. Ayar dosyaları (`preferences.json` ve arayüz ayarları) son kayıttakiyle aynıysa yazılmaz (sağlama toplamı `View::saved`); farklıysa arayüzü bekletmeden arka plandaki "Settings" iş parçacığı yazar (`saving.rs`). Kapanırken ve oturum kapatılırken `saving::flush` yazılanları bekler. Başarısız bir yazma bir sonraki kayıtta yeniden denenir.
  - **Derleme:** `[profile.release]` içinde `lto = "fat"`, `codegen-units = 1`, `strip = true` var: daha küçük ve hızlı bir exe; derleme GitHub'da daha uzun sürer. `panic = "abort"` kullanılmaz, çünkü `rustify-audio` bozuk dosyalardaki panikleri yakalar.
  - **Segment Heap:** `crates/rustify/fourify.manifest` exe'ye gömülür (`build.rs`). Windows 10/11 desteğini bildirir ve Windows'un Segment Heap'ini açar; bu, uzun süre çalışan programlarda bellek parçalanmasını ve heap'in boyunu azaltır.
  - **Açılış:** Pencere ilk kare çizilince görünür, ondan önce GPU boru hatları derlenir. DX12'nin derleyicisi (FXC) zamanın çoğunu cam efektinin iki boru hattında ve şekillerde harcar. Bu üçü ayrı iş parçacıklarında aynı anda derlenir (`rust-glass` `Renderer::new`): RTX 4060'ta toplam süre, makinenin o anki yüküne göre, 1,6–3,9 sn'den 0,8–2,7 sn'ye iner (aynı koşullarda art arda ölçülünce yaklaşık yarısı). Sistem fontları da (25–190 ms) pencere ve GPU kurulurken arka plandaki "fonts" iş parçacığında okunur; ilk dizilen yazı onları bekler (`TextEngine::ready`).
  - **Font yedekleri:** cosmic-text, fontta olmayan bir harfi önce kendi listelerinde, sonra sistemdeki her fontta arar. Hiçbir fontta olmayan bir harf (kontrol karakteri, tanımsız karakter, ikinci düzlemdeki özel kullanım alanı) bütün fontları (bu makinede 174 yüz, 382 MB) belleğe eşletiyor, o satır her yeniden dizildiğinde 2–5 ms tutuyordu. Şimdi kontrol karakterleri ve Unicode'un tanımsız karakterleri aynı bayt uzunluğunda bir boşlukla değiştirilir (`drawable`). Windows'ta yalnızca bir listedeki fontlar denenir (`Fallbacks`): cosmic-text'in listeleri, onlara eklenenler (N'Ko için Ebrima; nadir Çince için SimSun-ExtB, SimSun-ExtG, MingLiU-ExtB; Japonca için MS Gothic ve Meiryo) ve geniş kapsamlı birkaç font (Cambria Math, Arial Unicode MS, Nirmala UI…). Uygulamanın kendi fontları her zaman denenir.
  - **Kapaklar:** Kapak arka plandaki worker'da hazırlanır (`worker.rs` `prepare_cover`). Orada en fazla 512 px'e (büyük gösterimde 1280 px) küçültülür ve 80 px'lik bulanık arka planı yapılır. İkisinin mip seviyeleri de orada üretilir (`rust_glass::mip_levels`). Küçültme `fast_image_resize` ile (SIMD) yapılır; boyutlar `image`'ın kendi küçültmesindekiyle aynıdır. Arayüz iş parçacığı mip'leri hazır alır (`Context::add_image_with_mips`). 416 gerçek kapakla ölçüldü:
    - worker'da ortalama kapak 1,144 ms'den 0,530 ms'ye indi (mip'ler dahil);
    - 640 px ve üstü kapaklar 14,54 ms'den 2,94 ms'ye indi;
    - arayüz iş parçacığında kapak başına mip üretimi (0,238 ms, büyüklerde 0,7–1,7 ms) yerine yalnızca 0,015 ms'lik bir kopyalama kaldı.
  - **Yükleme bütçesi:** Bir karede GPU'ya en fazla 3 ms'lik kapak yüklenir (`rust-glass` `UPLOAD_BUDGET`), kalanlar sonraki karelere kalır. Böylece liste hızla kaydırılırken bir kerede gelen onlarca kapak kareyi takılmaz. Henüz yüklenmemiş kapak o karede boş görünür ve yüklenince yeniden çizilir.
  - **Kapak bütçesi GPU'daki boyutla sayılır:** 32 MB'lık bütçe, kapağın GPU'da gerçekten tuttuğu yere göre sayılır (`ui_kit::gpu_bytes`): her mip seviyesi ayrı, satırlar 256 bayta yuvarlanarak. Bu, ham piksellerin 1,3–2,4 katıdır (80 px 59 KB, 512 px 1,37 MB, 640 px 2,3 MB). Windows'ta (WDDM) GPU'da ayrılan her MB, işlemin özel belleğinde de görünür: 0, 60 ve 200 kapakla özel bellek 122, 161 ve 257 MB ölçüldü. Bütçe artık gerçekten 32 MB'ı tutar.
  - **Windows'la açılınca:** Fourify tepsiye açılırken (`start_minimized`) GPU ve boru hatları hemen kurulmaz (`rust-glass` `Options::gpu_delay`). 15 saniye sonra, arka plandaki "gpu setup" iş parçacığında ve düşük öncelikte kurulur, böylece açılışta masaüstü ve diğer programlar önce gelir. Pencere bu sürede açılırsa kurulum hemen yapılır ve beklenir.
    - winit pencerenin tanıtıcısını yalnızca pencerenin kendi iş parçacığına verir. Bu yüzden tanıtıcı orada alınıp kurulum iş parçacığına geçirilir (`Handles`); yüzey yine pencerenin iş parçacığında ayarlanır.
    - Denemede (RTX 4060) pencere 0,02 sn'de hazırdı; GPU önce kurulunca bu 0,76 sn sürüyordu. 15 sn dolmadan açılan pencerenin ilk karesi yaklaşık 0,8 sn sonra çizildi.
  - 0.2.7'de (Canvas henüz duruyordu) çalarken ölçülen: çalışma kümesi 218 MB, özel bellek 305 MB, 38 iş parçacığı, GPU belleği 221,6 MB (155,6 MB ayrılmış, 66 MB paylaşılan), işlemcinin %0,28'i, exe 51,8 MB.
  - 0.2.9'da pencere açıkken: çalışma kümesi 89,6 MB, özel bellek 264 MB, GPU belleği 188,9 MB (118 MB ayrılmış), exe 44,7 MB. Gizlendikten 10 sn sonra: çalışma kümesi 25,6 MB, GPU belleği 122,7 MB (58,9 MB ayrılmış).
- Linux/macOS paketleme dosyaları kaldırıldı; sürümler yalnızca Windows için çıkıyor.
- **YouTube Music (her zaman açık):** Hesap gerekmez. Aramada "YouTube Music" filtresi ve bölümü, ana sayfada "YouTube Music" çipi var (listeler, listelerin çalma listeleri, albümler). Kod `crates/rustify-core/src/youtube/`:
  - `innertube.rs`: music.youtube.com'un web API'si (istemci `WEB_REMIX`); arama, ana sayfa, listeler, albüm ve çalma listesi sayfaları. Arama "Şarkılar" ve "Videolar" filtrelerini birlikte sorar: birinin yüklediği bir şarkı yalnızca videolar arasında çıkar. Önce şarkılar, sonra videolar gelir; başlığı yazılanla aynı olan (büyük/küçük harf, noktalama ve Türkçe harfler fark etmeden) en üste geçer.
  - `ytdlp.rs`: Şarkının ses adresini [yt-dlp](https://github.com/yt-dlp/yt-dlp) bulur. Fourify onu kendisi taşımaz; açılışta (yoksa) GitHub sürümlerinden indirir, böylece ilk şarkı ya da Jam'de gelen ilk YT şarkısı beklemez. Dosyayı `SHA2-256SUMS` ile denetler, `%LOCALAPPDATA%\fourify\yt-dlp` altına koyar ve günde bir yeni sürüme bakar. `player_client=visionos` istemcisiyle çalışır, Deno/JavaScript gerekmez.
  - `hls.rs`: Ses HLS parçaları hâlinde gelir (ID3 + ADTS AAC, ~130 kbps). Parçalar birleştirilip çalara ve ses önbelleğine verilir (biçim `102`).
  - Şarkılar `ytm:<video id>`, albümler/listeler `ytm:album:<id>`, `ytm:playlist:<id>`. YouTube Music linkleri arama kutusuna yapıştırılabilir: albüm ve liste kendi sayfasını açar, şarkı linki aramada o tek şarkıyı gösterir. Ağla deneme: `cargo test -p rustify-core uploaded -- --ignored`.
  - **Tek başına açılan şarkının radyosu:** Linkten ya da tek başına açılan bir YT şarkısı, sitedeki gibi radyosuyla devam eder ("Sıradaki"; `innertube::radio`, `next` ile `RDAMVM<id>`, yaklaşık 50 şarkı). Önceden tek şarkı tek başına bir listeydi: "hepsini tekrarla" açıkken aynı şarkı sürekli çalıyor, kapalıyken müzik bitiyordu. Spotify'ın otomatik oynatması yalnızca Spotify şarkılarında çalışır. Şarkı çalmaya başlayınca radyo istenir ve aynı listenin sonuna eklenir (`rustify-player` `Engine::maybe_fetch_radio`, `QueueModel::extend_context`):
    - "hepsini tekrarla" açıkken radyonun tamamı döner;
    - yalnızca "bu şarkıyı tekrarla" açıkken şarkı tekrar çalar;
    - karışık çalmada yeni gelen şarkılar yalnızca sırası gelmemiş şarkıların arasına karışır, çalınmışlar tekrar gelmez (`mix`).
    - Arada başka bir liste başlatıldıysa geç gelen radyo eklenmez. Deneme: `cargo test -p rustify-core a_radio_of_youtube_music -- --ignored`.
    - Liste adı "Radyo: <şarkı>" olur (`Session::single`).
  - **Radyo bitmez:** İlk sayfanın sonunda bir sonraki sayfanın anahtarı gelir (`nextRadioContinuationData`). 5 ya da daha az şarkı kalınca arka planda sonraki sayfa istenir (`innertube::radio_more`, `next` ile `{"continuation": ...}`, yaklaşık 50 şarkı) ve eklenir. Sayfalarda öncekilerden çok şarkı tekrar eder, onlar atlanır (`seen_uris`). "Hepsini tekrarla" açıkken yeni sayfa istenmez, eldeki radyo döner. Yeni şarkı getirmeyen, anahtarsız ya da gelmeyen sayfa radyoyu bitirir (`QueueModel::take_radio`).
  - **YT albümü ve listesi bitince:** Önceden YT albümü, çalma listesi ya da arama sonuçları bitince müzik duruyordu (Spotify'ın otomatik oynatması YT şarkısı almaz). Şimdi otomatik oynatma açıkken son şarkının radyosu sıranın sonuna eklenir ve o da sayfa sayfa devam eder (`QueueModel::autoplay_seed`, `maybe_prefetch_autoplay`). Spotify'ın otomatik oynatması aynı kaldı. Deneme: `cargo test -p rustify-player radio`.
  - YT şarkılarında beğenme, çalma listesine ekleme, indirme ve Connect yok (yerel dosyalardaki gibi). Discord kartında music.youtube.com linki olur. Sözler LRCLIB'den.
  - YouTube bir gün bu yolu kapatabilir; o zaman önce yt-dlp'nin yeni sürümü beklenir (Fourify onu kendisi indirir).
- **Jam (birlikte dinleme, cihazlar panelinin en üstünde):** Spotify'ın Jam'i değil, Fourify'lar arasında çalışır. Biri "Jam başlat" der ve davet kodunu paylaşır, diğerleri kodu yazıp katılır (host dışında en fazla 8 kişi). Herkes şarkıyı kendi hesabından ya da YouTube Music'ten çalar; Fourify onları aynı şarkıda ve aynı yerde tutar. Kod: `crates/rustify/src/jam.rs` (ağ ve senkron), `jam_ui.rs` (kart):
  - Arada bizim sunucumuz yok. [iroh](https://github.com/n0-computer/iroh) iki uygulamayı doğrudan bağlar (UDP delik açma), olmazsa n0'ın genel relay sunucularından geçirir. Bağlantı uçtan uca şifrelidir (QUIC/TLS), relay içeriği göremez.
  - Davet kodu, host'un o Jam için ürettiği anahtarın 52 harflik base32 hâlidir. Her Jam'de yeni anahtar üretilir. Kodda IP adresi yoktur, adres n0'ın DNS'inden (pkarr) bulunur.
  - "Bağlantıyı kopyala" `https://jam.4cord.com/#<kod>` linkini kopyalar. Discord ve WhatsApp gibi uygulamalar `fourify://` linkini tıklanabilir göstermediği için davet bu sayfaya gider. Sayfa (`site/`) Fourify'ı `fourify://jam/<kod>` ile açar; açılmazsa kodu kopyalatır ve indirme linkini gösterir. Kod `#`'den sonra durduğu için sunucuya gitmez. Sayfada dış kaynak, çerez ya da sayaç yok. Katılma alanı düz kodu, `fourify://` linkini ve `jam.4cord.com` linkini (`https://` olsun olmasın) tanır.
  - Sayfa Vercel'de durur. `site/` derlenmeden olduğu gibi yayınlanır; `site/vercel.json` kodu yol olarak taşıyan linkleri (`jam.4cord.com/<kod>`) de bu sayfaya verir ve güvenlik başlıklarını ekler (CSP, `no-referrer`, çerçeve içinde açılmaz). `site/` değişikliği uygulama sürümü çıkarmaz. Bir kerelik kurulum: Vercel'de Add New → Project → `onlyfourhundredthree/4.fy` reposunu içe aktar → Root Directory `site`, Framework Preset "Other" → Deploy. Sonra Project → Settings → Domains'e `jam.4cord.com` ekle ve Vercel'in gösterdiği DNS kaydını gir (alan adı Vercel'deyse kendiliğinden olur). Vercel `main`'e her push'ta sayfayı yeniden yayınlar.
  - `fourify://` linkinin kendisi de çalışır. Kurulu Fourify, açılışta `HKCU\Software\Classes\fourify` altına kendini yazar (güncellemeler Setup'ı çalıştırmadığı için her açılışta bakılır); kaldırınca silinir. Windows linki `Fourify.exe --link "<link>"` olarak açar. Fourify açıksa link `WM_COPYDATA` ile açık pencereye geçer (`instance.rs`). Link Jam'e kendiliğinden katılmaz, çünkü katılmak IP adresini host'a gösterir: kodu karta yazar, cihazlar panelini açar ve "Katıl"ı bekler. `--link` ile açılışta satırdaki başka seçenekler dikkate alınmaz. Debug derlemeler linki üstlenmez.
  - Host, çalanı (şarkı, konum, saat, duraklatma) saniyede bir, değişince de hemen yollar. Misafir host'un saatini ping'le ölçer (NTP gibi, en hızlı cevap esas alınır) ve 300 ms'den fazla kayınca o yere atlar.
  - Misafir kendi başına duraklatabilir. Başka bir şarkı açarsa takip durur, "Birlikte dinle" ile geri döner. Misafirin "Sıraya ekle" ve "Sonra çal" istekleri host'un sırasına gider.
  - İzinler: Host, kartındaki listede her misafir için iki anahtar görür. Varsayılan olarak "Şarkı ekleyebilir" açık, "Çalmayı yönetebilir" kapalıdır.
    - Çalmayı yönetebilen misafir host'u takip ederken bir şarkı açarsa (en fazla 20 şarkılık listesiyle), atlarsa, duraklatırsa ya da ileri sararsa bu host'a gider ve herkeste olur.
    - İzni olmayan misafir şarkı açarsa eskisi gibi kendi başına kalır; duraklatma yine yalnızca kendisinde olur. Atlama ve ileri sarma ise "Jam sahibi çalmayı yönetmenize izin vermiyor" der.
    - Host her isteği o anki izne göre kendi tarafında da denetler. İzin değişince misafire `allowed` mesajıyla bildirilir. Eski sürüm misafirler bu mesajı yok sayar; eski sürüm host'a bağlanan misafir de eskisi gibi yalnızca şarkı ekleyebilir.
  - Takip sürerken misafirin otomatik devamı (autoplay ve geçişler) kapalı tutulur, Jam bitince ya da misafir kendi başına kalınca eski hâline döner; kapanışta kaydedilen de kullanıcının ayarıdır. Player yine de kendiliğinden başka şarkıya geçerse (çalan, Jam'in açtığı şarkının bağlamındaysa) bu misafirin seçimi sayılmaz, host'un şarkısı yeniden açılır. Host dururken açılan şarkı duraklatılmış yüklenir ve host çalmaya başlayınca o da çalar.
  - Yerel dosyalar paylaşılmaz. YouTube Music herkeste açık olduğundan YT şarkıları her misafirde çalar (eski sürümlerde YouTube Music kapalı olan misafir duyamıyordu). Karşıdan gelen şarkı bilgisi temizlenir: uzunluklar kısaltılır, kapaklar yalnızca Spotify ve YouTube sunucularından alınır.
  - Jam, Ayarlar'daki proxy'yi kullanmaz.
  - Testler: `cargo test -p rustify --bin Fourify jam` (senkron mantığı). İnternetle iki Jam'i bu bilgisayarda bağlayan deneme: `cargo test -p rustify --bin Fourify jam -- --ignored --nocapture`.
- **İstatistikler (yan menüde, Temalar'ın altında):** Spotify'ın yıllık özeti gibi, ama gün, hafta, ay ve yıl için. Kod `crates/rustify/src/stats.rs`:
  - Çalar kendi iş parçacığında saniyede bir izlenir; pencere kapalıyken ya da tepsideyken de. Paylaşılan runtime takılsa bile sayım durmaz (Connect'in 0.2.6'daki sorunu). Bir şarkı en az 30 saniye, kısaysa en az yarısı çalınınca sayılır (Spotify'ın kuralı). Duraklatılan süre sayılmaz. İki bakış arası 5 saniyeden uzunsa (bilgisayar uyuduysa) en fazla 5 saniye sayılır. DJ'in konuşmaları sayılmaz. Aynı şarkının baştan başlaması yeni bir dinlemedir.
  - Spotify şarkıları, YouTube Music ve bilgisayardaki dosyalar sayılır. Kayıt Connect'ten bağımsızdır. Yalnızca bu bilgisayarda çalan sayılır: telefonda çalanı Fourify'dan yönetmek sayılmaz. Kapanışta çalan şarkı, sayılacak kadar dinlendiyse kaydedilir.
  - Her dinleme `%LOCALAPPDATA%\fourify\stats\` içinde ayının dosyasına (ör. `2026-12.jsonl`) bir satır olarak eklenir. Satırda başladığı an, dinlenen süre, saat dilimi, şarkı, sanatçılar, albüm ve kapak adresi durur. Günü o anki saat dilimi belirler. Bozuk satır atlanır. Veriler hiçbir yere gönderilmez; silmek için klasörü silmek yeter.
  - Sayfada Gün/Hafta/Ay/Yıl seçimi ve öncekilere giden oklar var. Gösterilenler:
    - dinlenen dakika, dinlenme, şarkı ve sanatçı sayısı;
    - bir önceki döneme göre değişim;
    - saatlere, günlere ya da aylara göre grafik;
    - en çok dinlenen 10 şarkı ve 10 sanatçı (dinlenme sayısına, eşitse süreye göre).
  - Hafta pazartesi başlar. Sanatçının resmi yerine en son dinlenen şarkısının kapağı görünür.
  - Özet pencereden ayrı bir iş parçacığında hesaplanır. Yeni dinleme kaydedilince ya da gün değişince yenilenir.
  - Testler: `cargo test -p rustify --bin Fourify stats`.
- **Yalnızca Setup:** Kurulumsuz (portable) kullanım yok. Fourify yalnızca Setup'ın kurduğu yerden (kayıt defterindeki `InstallLocation`) çalışır; başka yerdeki her kopya Setup'ı açar (`setup.rs`, `runs_as_player`). Debug derlemeler geliştirme için doğrudan açılır. Sürümlerde yalnızca `-Setup.exe` var; güncelleyici de onu indirir, SHA-256'sını denetler ve sonundaki 16 baytlık `Fourify.Setup.v1` imini silip programı değiştirir.

## Yeni sürüm çıkarmak
Sürümler kendiliğinden çıkar (`.github/workflows/release.yml`, sürümü `scripts/release-plan.sh` hesaplar):
- `main`'e push edilince önce Test çalışır. Testler geçerse Release son sürümden bu yana uygulamaya giren bir şeyin değişip değişmediğine bakar. Değiştiyse bir sonraki yama sürümünü yayınlar: 0.2.0, 0.2.1, 0.2.2...
- Sadece README, CONTRIBUTING, FOURIFY.md, LICENSE, `scripts/`, `.github/`, `site/` (Jam davet sayfası) ya da galeri temaları değiştiyse sürüm çıkmaz. Uygulamaya gömülü temalar (`spotify.css`, `liquid-glass.css`) sayılır.
- Hesaplanan sürüm repoya geri yazılmaz. `Cargo.toml` serinin başladığı sürümde kalır, GitHub Desktop'ta pull gerekmez.
- Yama sürümlerinin notları commit mesajlarından yazılır. Uygulama bunlarda "Yenilikler" ekranını açmaz, sessizce güncellenir.
- Test ve derleme birkaç dakika sürer. Sonra sürüm Releases sayfasında yayınlanır, açık olan Fourify uygulamaları onu bir sonraki kontrolde görür.

Yeni bir seri (örneğin 0.3.0) için:
1. `Cargo.toml` içindeki `version` değerini `0.3.0` yap. `RELEASE_NOTES.md` dosyasının ilk satırını `# Fourify 0.3.0` yap ve "What’s new" altındaki 1-3 maddeyi yaz.
2. Commit at ve push et. Bu sürüm `RELEASE_NOTES.md` ile yayınlanır ve uygulama güncellendikten sonra bu maddeleri bir kez gösterir.

Actions → Release → Run workflow: `main`'i hemen yayınlar (bir şey değişmemiş olsa da), ya da `main`'in sürümü zaten varsa onu yeniden yayınlar.

## Güvenlik incelemesi (25.12.2026)
Uygulamanın bağlandığı adresler:
- Spotify: `*.spotify.com`, `*.scdn.co`, `*.spotifycdn.com` (giriş, katalog, çalma, Connect)
- `lrclib.net`: şarkı sözleri
- Bilgisayardaki Discord uygulaması (yerel bağlantı): Rich Presence
- `raw.githubusercontent.com/onlyfourhundredthree/4.fy` (`theme-gallery` dalı): paylaşılan CSS temaları. Bu dosyalar kod değil, sadece stil içerir.
- `api.github.com` ve `github.com`: güncelleyici, yalnızca `onlyfourhundredthree/4.fy` reposu için.
- YouTube Music: `music.youtube.com` (arama ve sayfalar), `*.googlevideo.com` (ses), `*.googleusercontent.com` / `i.ytimg.com` (kapaklar), `api.github.com` ve `github.com/yt-dlp/yt-dlp` (yt-dlp'nin kendisi).
- Yalnızca bir Jam sürerken: n0'ın relay sunucuları (`*.relay.n0.iroh.link`), adres defteri (`dns.iroh.link`) ve Jam'deki diğer Fourify'lar. Doğrudan bağlantıda Jam'dekiler birbirinin IP adresini görebilir.

Bilinmeyen bir sunucuya veri gönderen kod bulunmadı. Program yalnızca şu durumlarda başka program çalıştırıyor: dosya gezginini açmak, kaldırma sırasında kendi dosyasını silmek, güncelleme ve YouTube Music için yt-dlp (yalnızca şarkının ses adresini sormak için, `--ignore-config` ile). `build.rs` yalnızca git sürüm bilgisini okuyor ve Windows kaynaklarını derliyor.

Dikkat edilmesi gerekenler:
- `crates/rustify-core/src/playplay/data/*.bin.gz` (~13 MB): Spotify'ın şifre çözme adımı için hazır veri dosyaları (SpotiRip-Lossless, CC BY-NC-SA 4.0). Yerel bir sanal makinede yorumlanıyorlar, doğrudan makine kodu olarak çalışmıyorlar. Yalnızca indirme sırasında bellekte duruyorlar. Bu lisans yüzünden Fourify ticari amaçla dağıtılamaz.
- Spotify Connect her zaman açık: dinleme geçmişi ve durum bilgisi Spotify'a bildirilir (resmi uygulamada olduğu gibi). Discord paylaşımı kapalıysa ya da "Fourify" kartı seçiliyse Spotify oturumu gizli olur.
- `assets/fonts` içindeki yazı tipleri Spotify'a ait. Kişisel kullanım dışında dağıtmayın.
- Resmi olmayan bir istemci olduğu için Spotify hesabı kısıtlanabilir.

## Derleme
```powershell
cargo build --locked --release -p rustify
```
Çıktı: `target\release\Fourify.exe`

## Orijinal projeden güncelleme almak
Bu repo orijinal projenin geçmişini taşımıyor, `git pull` ile güncelleme gelmez. Spotify bir şeyi bozduğunda orijinal projede ilgili düzeltmeyi bulun (https://github.com/Davidonchik/rustify/commits) ve o değişikliği buraya elle taşıyın. Crate ve klasör adları (`rustify-*`) bu yüzden değiştirilmedi.
