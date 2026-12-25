# Katkı

Rust 1.90 ya da daha yenisi, MSVC araç zinciri ve Windows SDK gerekir.

```powershell
cargo test --locked --workspace
```

Testler Spotify hesabı, ağ ya da ses kartı istemez. `#[ignore]` ile işaretlenenler ister; nedeni yanlarında yazar. GitHub'daki **Test** iş akışı diğerlerini her gönderimde (push) ve pull request'te Windows üzerinde çalıştırır.

| Klasör | İçerik |
| --- | --- |
| `crates/rustify` | Masaüstü uygulaması (çıktısı `Fourify.exe`) |
| `crates/rustify-cli` | Komut satırı istemcisi |
| `crates/rustify-player` | Sıra, çalma ve parça yükleme |
| `crates/rustify-audio` | Çözme, ses çıkışı ve efektler |
| `crates/rustify-core` | Giriş, Spotify istekleri ve ses önbelleği |
| `crates/rustify-proto` | Spotify mesaj tanımları |
| `vendor/rust-glass` | Arayüz kütüphanesi |
| `themes` | Tema galerisi, bkz. [themes/README.md](themes/README.md) |

Klasör adlarındaki `rustify`, Fourify'ın dayandığı projeden gelir; değiştirmek orijinal projeden düzeltme taşımayı zorlaştırır.

Düzelttiğin bir hata için test ekle. Anahtarları, hesap adlarını ve cihaz kimliklerini issue'lara ve kayıtlara koyma.

Yeni sürüm çıkarmak [FOURIFY.md](FOURIFY.md) dosyasında anlatılır.
