<p align="center">
  <img src="docs/img/logo.png" width="92" alt="Фастик">
</p>
<h1 align="center">FastClipper</h1>
<p align="center">
  Находит моменты в эфирах Twitch, Kick и YouTube, нарезает записи и собирает клипы в 9:16 и 16:9.<br>
  Бесплатно для Windows. Без установки.
</p>
<p align="center">
  <b><a href="https://github.com/E1LlAS/FastClipper/releases/latest/download/FastClipper.exe">Скачать FastClipper.exe</a></b>
  &nbsp;·&nbsp; <a href="https://github.com/E1LlAS/FastClipper/releases/latest/download/FastClipper.zip">ZIP</a>
  &nbsp;·&nbsp; <a href="#как-начать">Как начать</a>
  &nbsp;·&nbsp; <a href="https://t.me/FastClipperApp">Telegram</a>
</p>

![FastClipper для Windows. Выбор момента, вебка, субтитры и монтаж с предпросмотром клипов на макете телефона](docs/img/fastclipper-overview.gif)

## Как начать

1. Запусти **FastClipper.exe**. Добавь стримера, вставь ссылку на запись или выбери файл на компьютере.
2. Для эфира включи слежение. Для записи в окне **«Разобрать видео»** выбери **«Лучшие моменты»** и нажми **«Найти моменты»**.
3. Открой клип двойным щелчком, поправь кадр и нажми **«Сохранить клип»**.

## Что умеет FastClipper

<table>
  <tr><th width="50%">Эфиры и клипы зрителей</th><th width="50%">Записи и ролики</th></tr>
  <tr>
    <td width="50%"><a href="docs/img/library.png"><img src="docs/img/library.png" width="100%" alt="Библиотека клипов разных стримеров"></a></td>
    <td width="50%"><a href="docs/img/bounds-lizok.png"><img src="docs/img/bounds-lizok.png" width="100%" alt="Границы клипа Лизок в исходной записи"></a></td>
  </tr>
  <tr><th width="50%">Субтитры и звук</th><th width="50%">Картинка и монтаж</th></tr>
  <tr>
    <td width="50%"><a href="docs/img/captions-evelone.png"><img src="docs/img/captions-evelone.png" width="100%" alt="Субтитры на клипе Evelone"></a></td>
    <td width="50%"><a href="docs/img/color-buster.png"><img src="docs/img/color-buster.png" width="100%" alt="Настройки изображения на клипе Buster"></a></td>
  </tr>
  <tr><th width="50%">Вебка и игра</th><th width="50%">Шаблоны и подборки</th></tr>
  <tr>
    <td width="50%"><a href="docs/img/layout-nix.png"><img src="docs/img/layout-nix.png" width="100%" alt="Кадрирование клипа Nix"></a></td>
    <td width="50%"><a href="docs/img/layout-shadow.png"><img src="docs/img/layout-shadow.png" width="100%" alt="Вертикальная компоновка клипа Shadowkekw"></a></td>
  </tr>
</table>

<details>
<summary><b>Как настроить голосовые команды</b></summary>

В настройках открой **«Клипы во время эфира»** и включи **«Сохранять по голосу в эфире»**. Там же задай время до и после команды. На Twitch длина клипа ограничена минутой.

Фастик слышит весь эфир, включая гостей. Повторы за 20 секунд дают один клип. Просьба «дайте клип» запись не запускает. Реакцию чата и громкость можно отключить отдельно.

</details>

<details>
<summary><b>Где найти черновики и готовые клипы</b></summary>

- **В работе** — черновики с первой правки. **История** — всё, что открывалось в редакторе.
- **Отредактированные** — сохранённые результаты. По умолчанию файлы лежат в `Видео\FastClipper`.
- **Изменить границы** создаёт копию из исходной записи без монтажа. Первый клип и его черновик сохраняются.

</details>

<details>
<summary><b>Что скачивается и где обрабатывается видео</b></summary>

Видео и речь обрабатываются на компьютере. Фастик сам скачивает FFmpeg и при необходимости yt-dlp. Модель «Быстро» для голосовых команд занимает около 670 МБ, «Точнее» для субтитров — 574 МБ.

</details>

<details>
<summary>Клипы Лизок и источники примеров</summary>

![Рамки вебки и игры в клипе Лизок](docs/img/editor-lizok.png)

Клипы lizok_ssk в демонстрационной библиотеке — [«А куда полетела?»](https://www.tiktok.com/@funny.moment.twitch/video/7711346709351157014), [«Очень смешно»](https://www.tiktok.com/@funny.moment.twitch/video/7711521767113674006) и [«Я взяла!»](https://www.tiktok.com/@funny.moment.twitch/video/7711344589327633686). В демонстрационном профиле названия, оценки, таймкоды и субтитры заданы вручную.

</details>

---

[Сообщить об ошибке](https://github.com/E1LlAS/FastClipper/issues/new/choose) · [Сборка из исходников](docs/build.md) · [Участие в разработке](CONTRIBUTING.md) · [Безопасность](SECURITY.md)

© 2026 Elias ([E1LlAS](https://github.com/E1LlAS)) и [modafinil7](https://github.com/modafinil7). Все права защищены.

FastClipper можно использовать бесплатно, в том числе для заработка на клипах. Условия использования и распространения определяет [лицензия](LICENSE). [Лицензии сторонних компонентов](THIRD-PARTY-NOTICES.txt) · fastclipperapp@gmail.com
