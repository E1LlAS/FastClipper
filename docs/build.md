## Сборка из исходников

Обычному пользователю это не нужно, готовый файл лежит в релизах. Сборка пригодится, если хочешь проверить код или собрать программу сам.

Нужны [Rust](https://rustup.rs) (stable, редакция 2024) и Visual Studio Build Tools с компонентом «Разработка классических приложений на C++».

```powershell
$env:CARGO_TARGET_DIR = "C:\fc-target"
cargo build --release --locked
```

Готовый файл: `C:\fc-target\release\fastclipper.exe`. Папка сборки вынесена в короткий путь, потому что в длинном пути не создаются файлы (ошибка LNK1104).

### Сборка для распространения

Чтобы локальные пути в диагностике Rust не раскрывали имя пользователя и расположение исходников, запусти сборку в отдельном окне PowerShell из корня проекта. Если кэш Cargo лежит за пределами домашней папки, добавь его путь в список.

```powershell
$env:CARGO_TARGET_DIR = "C:\fc-target"
$paths = @($env:USERPROFILE, $env:CARGO_TARGET_DIR, $PWD.Path)
$flags = foreach ($path in $paths) {
    "--remap-path-prefix=$path=/build"
    "--remap-path-prefix=$($path.Replace('\','/'))=/build"
}
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
cargo build --release --locked
```

Флаг меняет пути, которые записывает компилятор. Перед распространением отдельно проверь готовый EXE и содержимое архива.

### Локальное распознавание речи

Для автономного комплекта задай в PowerShell переменную $env:FC_TINYASR_CLI с полным путём к отдельному файлу tinyasr-cli.exe перед запуском Cargo. Сборка сверит размер и SHA-256 по src/subs/tiny_release.rs и упакует файл как установочный ресурс. Если переменная не задана, можно положить тот же проверенный файл рядом с программой в speech-tools/tinyasr-cli.exe. FastClipper запускает распознаватель отдельным процессом и обменивается WAV и JSON.

[Исходники tinyasr-cli](https://github.com/E1LlAS/FastClipper/tree/2a2ffba9b3f979ca98a8edaee21afe74289b186f) опубликованы отдельно вместе с Cargo.lock, библиотеками, моделями, лицензиями и инструкцией по сборке. При пересборке проверь полученный файл и обнови пару констант в src/subs/tiny_release.rs под свою сборку. Не отключай проверку. [Замеры и интерфейс](speech.md).

Обычная сборка из исходников не получает исправления с тем же номером версии. Для выпусков с отдельным номером сборки и проверкой подписи см. [подписанные обновления](../tools/signed-updates.md).

<details>
<summary>Проверки без окна и устройство кода</summary>

```powershell
fastclipper.exe --selftest отчёт.txt                    # ffmpeg, шрифты, Twitch, YouTube
fastclipper.exe --kicktest ник папка                     # Kick: канал, клипы, эфир, чат
fastclipper.exe --movietest "ссылка или файл" отчёт.txt  # поиск моментов в фильме
fastclipper.exe --ytrun "ссылка YouTube" отчёт.txt       # разбор ролика YouTube с нарезкой
fastclipper.exe --edittest ролик.mp4 папка               # редактор: надписи, субтитры, пресет, медиа, вырезка, сохранение
fastclipper.exe --nettest отчёт.txt                      # связь со всеми серверами, с которых программа качает
```

Проверка интерфейса со снимками экрана: задай переменную `FC_TEST=папка` и запусти программу. Она работает с настоящими настройками и списком клипов, поэтому запускай её на тестовом профиле.

Код в `src/`:

- `main.rs`: запуск, окно и ключи командной строки
- `app.rs`: главное окно и вкладки
- `editor_ui.rs`, `edit.rs`: редактор и сборка клипа через ffmpeg
- `engine.rs`: фоновые задачи (эфир, записи, YouTube, фильмы)
- `score.rs`: оценка моментов и границы клипа
- `twitch.rs`, `kick.rs`: доступ к Twitch и Kick
- `subs.rs`, `subs/tiny.rs` — локальное распознавание через TinyASR и Whisper, метки слов и название клипа по речи
- `upscale.rs`: чёткость нейросетью (Real-ESRGAN)
- `camfind.rs`: где на стриме вебка (устойчивые края кадра и лица, SeetaFace через rustface)
- `proxy.rs`: системный прокси Windows
- `update.rs`: проверка новой версии в Releases этого репозитория
- `ff.rs`, `extra.rs`, `player.rs`, `audio.rs`, `paint.rs`, `w.rs`, `store.rs`: ffmpeg, yt-dlp, просмотр, звук, текст, элементы окна, настройки
- `selftest.rs`: сценарий проверки интерфейса

`tools/notices.py` собирает `THIRD-PARTY-NOTICES.txt` из лицензий зависимостей.

</details>
