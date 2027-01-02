<h1 align="center">
  <img src="assets/logo_wordmark.png" width="360" alt="Fourify">
</h1>

<p align="center">
  <strong>Az RAM kullanan, Rust ile yazılmış yerel (native) bir Spotify oynatıcısı.</strong><br>
  <sub>403 Developer Team</sub>
</p>

<p align="center">
  <a href="https://github.com/onlyfourhundredthree/4.fy/releases/latest"><img src="https://img.shields.io/github/v/release/onlyfourhundredthree/4.fy?style=flat-square&label=s%C3%BCr%C3%BCm" alt="Son sürüm"></a>
  <img src="https://img.shields.io/badge/platform-Windows-2563EB?style=flat-square" alt="Platform: Windows">
  <img src="https://img.shields.io/badge/Rust-2021-000000?style=flat-square&logo=rust&logoColor=white" alt="Rust 2021">
  <a href="LICENSE"><img src="https://img.shields.io/badge/lisans-MIT-7C3AED?style=flat-square" alt="MIT lisansı"></a>
</p>

Fourify, resmi Spotify uygulamasının kurulu olmasını gerektirmez. Çalma, giriş, katalog, önbellek ve ses işleme bu projenin içinde yapılır. Spotify AB ile bir bağlantısı yoktur.

## İndir

[Releases](https://github.com/onlyfourhundredthree/4.fy/releases/latest) sayfasından `Fourify-<sürüm>-windows-x86_64-Setup.exe` dosyasını indir. Fourify'ı Windows hesabına kurar (yönetici izni istemez), Başlat menüsüne ve isteğe bağlı olarak masaüstüne kısayol ekler. "Yüklü uygulamalar" listesinden kaldırılabilir.

Fourify yalnızca kurulduğu yerden çalışır; kurulumsuz (portable) kullanım yoktur. Setup bu depodaki kaynak koddan GitHub Actions ile derlenir ve `SHA256SUMS.txt` ile doğrulanabilir. Uygulama yeni sürümleri aynı sayfadan kendisi indirir ve SHA-256 ile denetler.

## Özellikler

- Ana sayfa, arama, kitaplık, çalma listeleri, albümler, sanatçılar ve podcast'ler
- Sıra, karıştırma, tekrar, otomatik çalma ve yumuşak geçişler
- Ogg Vorbis, FLAC ve yerel dosyalar; küçük bir ses tamponu ve disk önbelleği
- 6/12 bantlı ekolayzer, hazır ayarlar, limiter, spektrum ve efektler
- Slowed, sped up ve reverb: çalan her şarkı için, oynatıcının üç nokta menüsünde
- Haftalık Keşif'in eski haftaları: Spotify listeyi yenilese de önceki şarkılar saklanır
- Çalma listesinin içinde arama: şarkı, sanatçı ya da albüm adıyla
- Tüm şarkılar aynı ses düzeyinde: biri bağırıp öbürü fısıldamaz (Ayarlar → Ses'ten kapatılır)
- Liquid Glass, Yüzen ada ve Spotify görünümleri, tema galerisi ve kendi temanı canlı düzenleme
- Kelime ya da satır vurgulu şarkı sözleri (Spotify ve LRCLIB); tam ekranda 10 animasyonlu görünüm (neon, kuzey ışıkları, yıldızlar, dalga, ışıltı, zıplama, daktilo, sahne ışığı, korlar, yankı)
- Discord'da "Fourify dinliyor" kartı ya da her zamanki Spotify kartı
- Medya tuşları, kulaklık kontrolleri ve sistem tepsisi
- Spotify Connect (beta) ile telefondan kontrol ve cihaz değiştirme
- İsteğe bağlı YouTube Music: hesapsız arama, listeler, albümler ve çalma (bilgisayarda [yt-dlp](https://github.com/yt-dlp/yt-dlp) ile, telefonda doğrudan YouTube'dan; sürümü Ayarlar → Hakkında'da)
- Jam: diğer Fourify kullanıcılarıyla aynı şarkıyı aynı anda dinleme, davet koduyla ya da `fourify://jam/...` linkiyle ve sunucusuz ([iroh](https://github.com/n0-computer/iroh) ile; cihazlar panelinde)
- Bağlantı denetimi: bir şey açılmıyorsa hangi sunucuya ulaşılamadığını ve ne yapılacağını söyler (Ayarlar → Genel)
- Tek kopya: Fourify'ı yeniden açmak, açık pencereyi öne getirir
- Topluluk: şu an kaç kişinin Fourify kullandığı ve hangi sanatçıyı kaç kişinin dinlediği (İstatistikler → Topluluk), yalnızca sayı olarak

## Discord

Discord masaüstü uygulaması açıkken Fourify'da **Ayarlar → Hesaplar → Discord → Dinleme etkinliğini paylaş** seçeneğini aç. **Discord'da şöyle göster** seçimi:

- **Fourify**: Discord'da "Fourify dinliyor" yazar; şarkı adı, sanatçı, albüm kapağı ve ilerleme çubuğu görünür. Herkese açık şarkılarda başlığa ya da kapağa tıklamak şarkıyı Spotify'da açar; kartta bir de "Spotify'da çal" butonu olur (Discord bunu yalnızca başkalarına gösterir).
- **Spotify** (varsayılan): her zamanki Spotify kartı. Discord'da **Bağlantılar** altında Spotify'ı bağla, durum olarak göstermeyi aç ve Fourify'da Spotify Connect (beta) açık kalsın.

## Temalar

Temalar küçük CSS dosyalarıdır, kod çalıştıramazlar. **Temalar** sayfası onları klasöründen yönetir: tak, düzenle, çoğalt, kaldır. Renkleri tek tek seçmek ve özel CSS yazmak için aynı sayfada **Temanı özelleştir** bölümü var. Galeri bu deponun `theme-gallery` dalından yüklenir. Kendi temanı uygulamadaki **Herkese öner** düğmesiyle gönderebilirsin; ayrıntılar [themes/README.md](themes/README.md) dosyasında.

## Kaynaktan derleme

Gerekenler: Rust (2021 sürümü), MSVC araç zinciri ve Windows SDK.

```powershell
cargo build --locked --release -p rustify
```

Çıktı `target\release\Fourify.exe` dosyasıdır. Kurulu olmadığı için açılınca Setup gösterir; geliştirirken `cargo run -p rustify` (debug derleme) uygulamayı doğrudan açar. `.\scripts\package-windows.ps1` Setup dosyasını `dist\windows` klasörüne hazırlar. Testler:

```powershell
cargo test --locked --workspace
```

## Veri ve gizlilik

Giriş bilgileri ve ayarlar yalnızca bu bilgisayarda, `%LOCALAPPDATA%\fourify` klasöründe tutulur. Spotify Connect açıkken çalınan şarkılar Spotify geçmişine işlenir. Sorun giderme için tutulan `connect.log` dosyası 64 KiB'de sıfırlanır; anahtar, cihaz kimliği ya da şarkı bilgisi içermez.

Bilgisayarda YouTube Music açılırsa Fourify, yt-dlp'yi GitHub'dan indirip `%LOCALAPPDATA%\fourify\yt-dlp` klasörüne koyar. Telefonda yt-dlp indirilmez; ses adresi doğrudan YouTube'dan istenir. YouTube'a hesap bilgisi gönderilmez. YouTube Music resmî bir API sunmadığı için bu özellik her an çalışmaz hâle gelebilir.

Jam sürerken Fourify'lar birbirine doğrudan ya da n0'ın genel relay sunucuları üzerinden, uçtan uca şifreli bağlanır. Karşıya yalnızca adınız (Spotify profil adı), çalan şarkı ve konumu, sıraya eklemek istediğiniz şarkılar gider. Doğrudan bağlantıda Jam'dekiler birbirinin IP adresini görebilir; kodu yalnızca tanıdıklarınızla paylaşın. Bir davet linki Fourify'ı açar ama Jam'e kendiliğinden katılmaz; katılmak için "Katıl"a basmanız gerekir. Kurulu Fourify, `fourify://` linklerini açabilmek için `HKCU\Software\Classes\fourify` kaydını tutar; kaldırınca silinir.

İstatistikler → Topluluk herkese aynı anonim sayıları gösterir: şu an kaç kişinin Fourify'ı açık, kaçı müzik dinliyor, hangi sanatçıyı kaç kişi dinliyor; bugün, son 7 ve son 30 günde kaç kişi kullandı ve hangi tür cihazda. Bunun için Fourify açıkken birkaç dakikada bir Fourify'ın sitesine (`jam.4cord.com`) üç şey gönderir: cihaz türü (Windows, Android…), o an çalan şarkının sanatçısı ve bu kuruluma ait rastgele bir numara. Şarkı adı, Spotify hesabı ya da adınız gitmez; yerel dosyaların ve podcast'lerin adı da gitmez. Numara yalnızca aynı Fourify'ı iki kez saymamak içindir ve kimseye gösterilmez. Fourify kapanınca sanatçı en geç 12 dakikada sayılardan çıkar, sonra sunucudan da silinir; 30 gün açılmayan kurulum tamamen unutulur. Az kişi çevrimiçiyken sizi tanıyan biri sayılardan ne dinlediğinizi tahmin edebilir. Göndermeyi Ayarlar → Genel → **Anonim kullanım istatistikleri gönder** kapatır; kapatınca sitedeki kaydınız da hemen silinir.
## Sınırlamalar

- Widevine / MP4 video içerikleri (müzik videoları, video podcast'ler) desteklenmez.
- Ücretsiz hesapta sesli kitaplar Premium isteyebilir.
- Connect deneyseldir; uzaktan sıra düzenleme ve Spotify'ın kendi Jam'i yoktur. Fourify'ın Jam'i yalnızca Fourify'lar arasında çalışır.
- Jam, bu bilgisayarda çalanı paylaşır; Connect ile başka bir cihazda çalan paylaşılmaz.

## Lisans ve teşekkür

Fourify, 403 Developer Team tarafından geliştirilir ve MIT lisanslı açık kaynak [Rustify](https://github.com/Davidonchik/rustify) projesine dayanır. MIT lisansı gereği orijinal telif notu [LICENSE](LICENSE) dosyasında korunur.

Program, [SpotiRip-Lossless](https://github.com/mcbabel/SpotiRip-Lossless) projesinin CC BY-NC-SA 4.0 lisanslı PlayPlay kaynaklarını içerir (`crates/rustify-core/src/playplay/data/NOTICE.md`). CC BY-NC-SA lisansı nedeniyle Fourify ticari amaçla dağıtılamaz.
