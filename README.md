<img src="docs/icon.png" width="96" align="right" alt="">

# YaTube Music

Неофициальный плеер: очередь и рекомендации собирает Яндекс Музыка, а играет она сама или YouTube Music.

> **Android, версия 26 и раньше: обновление кнопкой не встанет.** Сменилась подпись приложения. Удалите приложение, скачайте **[новую версию для Android](https://raw.githubusercontent.com/evonext/yatube-music/files-28/YaTube-Music-Android.apk)** и откройте файл. Лайки и плейлисты в аккаунте останутся, войти придётся заново. Так нужно сделать один раз.

**[Страница загрузок](https://evonext.github.io/yatube-music/)**: сама подскажет, какой файл нужен, и как его поставить.

| Версия | Скачать | Где работает | Обновление |
|---|---|---|---|
| Windows | [zip](https://raw.githubusercontent.com/evonext/yatube-music/files-28/YaTube-Music-Windows.zip) | 10 и 11, без установки и прав администратора | само, включается после перезапуска |
| Android | [apk](https://raw.githubusercontent.com/evonext/yatube-music/files-28/YaTube-Music-Android.apk) | 8 и новее, arm64 | предлагает сама, ставится одной кнопкой. Версии старше 27 один раз надо удалить вручную: сменилась подпись |
| Лёгкая Android | [apk](https://raw.githubusercontent.com/evonext/yatube-music/files-28/YaTube-Music-Lite.apk) | с Android 4.0, старые телефоны и магнитолы, без YouTube | предлагает сама |
| Android ТВ | [apk](https://raw.githubusercontent.com/evonext/yatube-music/files-28/YaTube-Music-AndroidTV.apk) | с Android 5, любой процессор, пульт, без YouTube | предлагает сама |
| Samsung TV | [wgt](https://raw.githubusercontent.com/evonext/yatube-music/files-28/YaTube-Music-Samsung.wgt) | Tizen 6 и новее, без YouTube, ставится через [Apps2Samsung](https://github.com/Apps2Samsung/Apps2Samsung/releases/latest) | начинка обновляется сама |
| Chrome, Edge, Яндекс Браузер | [zip](https://raw.githubusercontent.com/evonext/yatube-music/files-28/YaTube-Music-Chrome.zip) | расширение, плеер во вкладке, без YouTube | скажет, что вышла новая |
| Firefox | [xpi](https://raw.githubusercontent.com/evonext/yatube-music/files-28/YaTube-Music-Firefox.xpi) | то же, пока без подписи Mozilla: до перезапуска браузера | вручную |

## Что умеет

- «Моя волна», лайки, плейлисты, поиск, тексты по строкам, FLAC.
- Источник на выбор: Яндекс или YouTube Music (Windows и полная Android). Для YouTube задаётся порядок: трек, видео, Яндекс.
- Студийная запись вместо концертной, если концерт лежит под обычным названием (Windows и полная Android). Отключается в настройках.
- На телевизорах, приставках, в браузере и в лёгкой Android YouTube нет: там играет Яндекс и оригиналы без цензуры.
- Оригиналы вместо зацензуренных версий: базы [ym-liberty-db](https://github.com/gagayhhad-tech/ym-liberty-db) и FckCensor или своя папка с файлами.
- Несколько аккаунтов Яндекса с переключателем (кроме лёгкой версии).
- Переходы на выбор: дым раздувается из середины, экран собирается из дыма, его сдувает ветром или закрывают клубы. По умолчанию выключены, скорость настраивается (Windows).
- Сведение треков, как у диджея (Windows, Android, телевизоры и браузер).
- Дым за обложкой: откликается на бас, голос, тарелки или всю музыку.

YouTube Music играет в своём обычном окне, звук оттуда не вытаскивается и не скачивается.

## Сборка

Нужны Rust, для Android ещё SDK и NDK, для Windows с Linux ещё `cargo-xwin`.

| Скрипт | Что собирает |
|---|---|
| `tools/win.sh` | exe для Windows |
| `tools/apk_test.sh` | APK для Android |
| `tools/lite.sh` | лёгкая версия |
| `tools/atv.sh` | Android ТВ |
| `tools/tv.sh` | Samsung TV и файл для её обновления |
| `tools/web.sh` | расширение для Chrome и Firefox |

APK подписываются ключом `tools/test.keystore`. В репозитории его нет: без него первая же сборка сделает свой, и поверх чужой такая версия не встанет.

Что вышло последним и где лежит, приложения читают из `version.json`.

## Откуда взялось

Это изменённая версия [yamusic-rs](https://github.com/SpolzerMod/yamusic-rs) 1.1.10 (коммит `508c3bb`) от SpolzerMod. Изменения сделаны в ноябре и декабре 2026 года: YouTube Music, дым, подмена на оригиналы, сведение, аккаунты, версии для ТВ и Android 4, обновления.

Лицензия [GPL-3.0](LICENSE), как и у оригинала. Проект не связан с Яндексом, Google, YouTube и Samsung.
