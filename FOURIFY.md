# Fourify

Rustify'ın (https://github.com/Davidonchik/rustify, MIT) kişisel kullanım için uyarlanmış kopyası.

## Yapılan değişiklikler
- Görünen ad her yerde **Fourify**: pencere başlığı, tepsi, kurulum, Spotify Connect cihaz adı, çeviriler.
- Program dosyası `Fourify.exe`. Windows simgesi `assets/fourify.ico`.
- Veriler `%LOCALAPPDATA%\fourify` klasöründe tutulur. Orijinal Rustify ile ayar ya da oturum paylaşılmaz.
- **Otomatik güncelleme yalnızca kendi repondan:** Uygulama `onlyfourhundredthree/4.fy` reposunun en son GitHub sürümüne bakar (`crates/rustify/src/updater.rs` içinde `RELEASES_API`). Sürümler GitHub Actions'ta bu reponun kaynak kodundan derlenir.

## Yeni sürüm çıkarmak
1. `Cargo.toml` içindeki `version` değerini artır (örneğin `0.2.1`). `RELEASE_NOTES.md` dosyasının ilk satırını `# Fourify 0.2.1` yap ve "What’s new" altındaki maddeleri güncelle.
2. Commit at ve gönder (push).
3. GitHub'da Actions → Release → Run workflow.
4. Birkaç dakika sonra sürüm Releases sayfasında yayınlanır. Açık olan Fourify uygulamaları güncellemeyi bir sonraki açılışta görür.
- Logo: `assets/fourify_logo.svg`, `assets/fourify_wordmark.svg`, `assets/fourify_logo.png`.

## Güvenlik incelemesi (25.12.2026)
Uygulamanın bağlandığı adresler:
- Spotify: `*.spotify.com`, `*.scdn.co`, `*.spotifycdn.com` (giriş, katalog, çalma, Connect)
- `lrclib.net`: şarkı sözleri
- Bilgisayardaki Discord uygulaması (yerel bağlantı): Rich Presence
- `raw.githubusercontent.com/Davidonchik/rustify` (theme-gallery dalı): Temalar sayfası paylaşılan CSS temalarını buradan alır. Bu dosyalar kod değil, sadece stil içerir.
- `api.github.com` ve `github.com`: güncelleyici, yalnızca `onlyfourhundredthree/4.fy` reposu için.

Bilinmeyen bir sunucuya veri gönderen kod bulunmadı. Program yalnızca şu durumlarda başka program çalıştırıyor: dosya gezginini açmak, kaldırma sırasında kendi dosyasını silmek ve (artık kapalı olan) güncelleme. `build.rs` yalnızca git sürüm bilgisini okuyor ve Windows kaynaklarını derliyor.

Dikkat edilmesi gerekenler:
- `crates/rustify-core/src/playplay/data/*.bin.gz` (~13 MB): Spotify'ın şifre çözme adımı için hazır veri dosyaları (SpotiRip-Lossless, CC BY-NC-SA 4.0). Yerel bir sanal makinede yorumlanıyorlar, doğrudan makine kodu olarak çalışmıyorlar. İçerikleri incelenemiyor.
- Spotify Connect açıkken dinleme geçmişi ve durum bilgisi Spotify'a bildirilir (resmi uygulamada olduğu gibi). Ayarlar → Playback'ten kapatılabilir.
- Discord: varsayılan olarak resmi Spotify kartı gösterilir ("Spotify dinliyor"). Bunun için Discord → Ayarlar → Bağlantılar'dan Spotify hesabının bağlı ve "Spotify'ı durum olarak göster" seçeneğinin açık olması, Fourify'de de Spotify Connect'in açık olması gerekir. Ayarlar'dan "Fourify" seçilirse orijinal projenin Discord uygulaması kullanılır ve Discord'da "Rustify" adı görünür. GitHub butonu kaldırıldı.
- `assets/fonts` içindeki yazı tipleri Spotify'a ait. Kişisel kullanım dışında dağıtmayın.
- Resmi olmayan bir istemci olduğu için Spotify hesabı kısıtlanabilir.

## Derleme
```powershell
cargo build --release -p rustify
```
Çıktı: `target\release\Fourify.exe`

## Orijinal projeden güncelleme almak
Bu repo orijinal projenin geçmişini taşımıyor, `git pull` ile güncelleme gelmez. Spotify bir şeyi bozduğunda orijinal projede ilgili düzeltmeyi bulun (https://github.com/Davidonchik/rustify/commits) ve o değişikliği buraya elle taşıyın.
