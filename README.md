<p align="center">
  <a href="https://github.com/E1LlAS/FastClipper/releases/latest"><img src="docs/img/111/fastclipper.svg" width="100%" alt="FastClipper"></a>
</p>

<h3 align="center">Автонарезка стримов с&nbsp;Twitch,&nbsp;Kick&nbsp;и&nbsp;YouTube</h3>
<p align="center">В&nbsp;записях Фастик учитывает контекст, а&nbsp;в&nbsp;эфире реагирует на&nbsp;чат, громкость и&nbsp;команду&nbsp;«Клип!».</p>

<p align="center">
  <a href="https://github.com/E1LlAS/FastClipper/releases/latest/download/FastClipper.exe"><img src="docs/img/111/windows.svg" width="192" height="44" alt="Скачать FastClipper для Windows (EXE)"></a>
  <a href="README.en.md"><img src="docs/img/111/eng.svg" width="82" height="44" alt="Eng — Read in English"></a>
</p>
<p align="center">
  <a href="docs/guide.md">Как&nbsp;начать</a> · <a href="docs/CHANGELOG.md#1122">v1.1.2.2</a> · <a href="https://t.me/FastClipperApp">Telegram</a>
</p>

<p>
  <a href="docs/img/live-clips.webp">
    <picture>
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/img/live-clips.webp">
      <img src="docs/img/library-demo.webp" width="100%" alt="В библиотеке появляется новый клип с эфира. Открыть снимок библиотеки в полном размере.">
    </picture>
  </a>
</p>

<details>
<summary><b>Как Фастик выбирает моменты</b></summary>

<p>В&nbsp;эфире Фастик замечает всплески чата и громкости. По голосовой команде «Клип!» он может сохранить даже тихий момент. Ты выбираешь, сколько секунд оставить до и после события.</p>

<p><a href="docs/img/live-settings.webp"><img src="docs/img/live-settings.webp" width="100%" alt="Настройки автоклипов по реакции чата, громкости и голосовым командам."></a></p>

<p>В&nbsp;записях Фастик ищет паузы, чтобы не обрезать фразу или реакцию. С распознаванием речи он уточняет границы фразы. Если клип начинается с ответа, при отборе с Qwen Фастик может захватить и сам вопрос.</p>

<p>Нажми на пик на тепловой карте, чтобы посмотреть этот момент.</p>

<p><a href="docs/img/activity-map.webp"><img src="docs/img/activity-map.webp" width="100%" alt="Тепловая карта записи с пиками громкости и границами выделенного фрагмента."></a></p>

</details>

<h3>Один клип в двух форматах</h3>

<p>Настрой кадр отдельно для <b>9:16</b> и&nbsp;<b>16:9</b>. Сохрани обе версии сразу.</p>

<p><a href="docs/img/vertical-editor.webp"><img src="docs/img/vertical-editor.webp" width="100%" alt="Игра и вебка на исходном видео слева. Справа показан вертикальный клип 9:16."></a></p>

<h3>Автосубтитры</h3>

<p>TinyASR распознаёт речь без интернета. Текст и время каждой реплики можно исправить. <a href="docs/speech.md">Сравнить&nbsp;с&nbsp;Whisper</a></p>

<p><a href="docs/img/auto-captions.webp"><img src="docs/img/auto-captions.webp" width="100%" alt="Субтитры в вертикальном превью. Справа можно исправить реплику и время её показа."></a></p>

<p align="center">И ещо многа многа всево...</p>

<hr>

<p align="center">
  <sub><a href="docs/guide.md">Руководство</a> · <a href="docs/build.md">Сборка</a> · <a href="https://github.com/E1LlAS/FastClipper/issues/new/choose">Поддержка</a> · <a href="LICENSE">Лицензия</a></sub><br>
  <sub>© 2026 <a href="https://github.com/E1LlAS">Elias</a> и <a href="https://github.com/modafinil7">modafinil7</a>. Все права защищены.</sub>
</p>
