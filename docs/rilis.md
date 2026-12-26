# Rilis dan cek versi

Cek versi dan Install Update di About membaca rilis GitHub `andyhap/wictop` tanpa token. Cara kerja dan
keamanannya: [modul/about-update.md](modul/about-update.md).

## Token (opsional)

Hanya perlu bila repo tertutup atau GitHub membatasi laju permintaan. Tombol **Set Token** muncul di About setelah
cek gagal dengan salah satu galat itu.

1. GitHub > Settings > Developer settings > Personal access tokens > **Fine-grained tokens** > Generate new token.
2. **Repository access**: *Only select repositories* > repo wictop saja.
3. **Permissions** > Repository permissions > **Contents: Read-only** (Metadata read-only ikut otomatis). Tidak ada izin lain.
4. **Expiration**: pilih masa berlaku (mis. 90 hari). Setelah kedaluwarsa About menampilkan "Token rejected or expired";
   buat token baru dan tempel lagi lewat **Set Token**.
5. Salin token, klik **Set Token**, tempel (Ctrl+V), lalu **Save**. Token tersimpan di Credential Manager dan tidak
   ditampilkan lagi. Hapus: Set Token > **Remove** (atau Windows Credential Manager, entri `wictop/github-token`).

## Menerbitkan rilis

1. Naikkan `version` di `Cargo.toml` (mis. `0.1.1`).
2. Build: `./build.sh build --release`.
3. Commit, lalu buat tag `vX.Y.Z` (mis. `v0.1.1`) dan push tag.
4. GitHub > Releases > Draft a new release > pilih tag > terbitkan (bukan draft, bukan pre-release: endpoint
   `latest` mengabaikan keduanya). Unggah `wictop-setup.exe` (dibangun dengan `installer/build.sh`, lihat [installer.md](installer.md)) dan `wictop.exe` sebagai aset.
5. About menampilkan "Version X.Y.Z available" bila tag lebih besar dari versi yang berjalan.
   Bila wictop itu terpasang lewat `wictop-setup.exe` dan rilis punya aset `wictop-setup.exe`, tombolnya
   **Install Update** (unduh, periksa ukuran/SHA-256, jalankan pemasang senyap, wictop dibuka lagi); selain itu
   (salinan portabel/dev, atau rilis tanpa `wictop-setup.exe`) tombolnya **Open Release Page** dan exe diganti manual.
   Karena itu SELALU unggah `wictop-setup.exe` (nama persis) pada tiap rilis. wictop tidak menulis ke exe-nya sendiri.

Aturan versi: `major.minor.patch`; tag dengan huruf atau akhiran (mis. `v1.0-beta`) dianggap tak terduga.
