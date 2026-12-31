<p align="center">
  <a href="https://github.com/E1LlAS/FastClipper/releases/latest"><img src="docs/img/111/fastclipper.svg" width="100%" alt="FastClipper"></a>
</p>

<h3 align="center">Автонарезка стримов с&nbsp;Twitch,&nbsp;Kick&nbsp;и&nbsp;YouTube</h3>
<p align="center">Фастик реагирует на чат, громкость эфира и&nbsp;голосовую команду&nbsp;«Клип!».</p>

<p align="center">
  <a href="https://github.com/E1LlAS/FastClipper/releases/latest/download/FastClipper.exe"><img src="docs/img/111/windows.svg" width="192" height="44" alt="Скачать FastClipper для Windows (EXE)"></a>
  <a href="README.en.md"><img src="docs/img/111/eng.svg" width="82" height="44" alt="Eng — Read in English"></a>
</p>
<p align="center">
  <a href="docs/guide.md">Как начать</a> · <a href="docs/CHANGELOG.md#1122">Версия 1.1.2.2</a> · <a href="https://t.me/FastClipperApp">Telegram</a>
</p>

<p>При первом запуске нажми <b>«Скачать и начать»</b>. FastClipper скачает недостающее и проверит FFmpeg, FFprobe, FFplay и yt-dlp в своём профиле. Нейросети можно добавить позже в настройках.</p>

<p>Чтобы смонтировать видео с компьютера, выбери <b>«Открыть файл» → «Вся запись» → «Открыть в редакторе»</b>. Подрежь ролик и нажми <b>«Экспорт MP4»</b>. Проверь примерный размер и папку. После экспорта найти файл можно через <b>«Очередь» → «В папке»</b>.</p>

<p>Вставь ссылку на клип, запись, канал или видео на экране <b>«Новый клип»</b> или в разделе <b>«Клипы»</b>. Кнопка покажет, что произойдёт дальше. Наведи курсор на обложку для предпросмотра без звука, на оценку — чтобы узнать, откуда взялся балл.</p>

<p>В библиотеке нажми <b>«Отбор»</b>. Стрелка вправо оставляет клип, влево пропускает его. В итогах выбери <b>«Шаблон и экспорт»</b>, чтобы проверить монтаж, субтитры и звук перед экспортом выбранных роликов.</p>

<p>
  <a href="docs/img/live-clips.webp">
    <picture>
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/img/live-clips.webp">
      <img src="docs/img/library-demo.webp" width="100%" alt="В библиотеке появляется новый клип с эфира. Двойной щелчок открывает его в редакторе.">
    </picture>
  </a>
</p>

<details>
<summary><b>Как Фастик выбирает моменты</b></summary>

<p>Выбери, на что Фастику реагировать и сколько секунд сохранить до и после события.</p>

<p><a href="docs/img/live-settings.webp"><img src="docs/img/live-settings.webp" width="100%" alt="Настройки автоклипов. Реакция чата, громкость и голосовые команды."></a></p>

<p>На тепловой карте записи нажми на пик, чтобы посмотреть момент. Если включить отбор с Qwen, модель оценит фрагменты до сохранения. Дубли одного момента можно раскрыть кнопкой <b>«Все варианты»</b>.</p>

<p><a href="docs/img/activity-map.webp"><img src="docs/img/activity-map.webp" width="100%" alt="Тепловая карта записи с пиками громкости и границами выделенного фрагмента."></a></p>

</details>

<h3>Один клип в двух форматах</h3>

<p>Задай кадр для каждой сцены. При&nbsp;экспорте выбери <b>«Два&nbsp;файла&nbsp;·&nbsp;9:16&nbsp;и&nbsp;16:9»</b>.</p>

<p><a href="docs/img/vertical-editor.webp"><img src="docs/img/vertical-editor.webp" width="100%" alt="Игра и вебка на исходном видео слева. Справа показан вертикальный клип 9:16."></a></p>

<h3>Автосубтитры</h3>

<p>Встроенная <b>TinyASR</b> распознаёт речь без интернета. Для шумных записей можно отдельно установить Whisper. <a href="docs/speech.md">Сравнение моделей</a></p>

<p><b>Безопасные зоны</b> покажут, где кнопки Shorts, Reels или&nbsp;TikTok могут закрыть текст.</p>

<p><a href="docs/img/auto-captions.webp"><img src="docs/img/auto-captions.webp" width="100%" alt="Субтитры в вертикальном превью. Справа можно исправить реплику и время её показа."></a></p>

<hr>

<p align="center">
  <sub><a href="docs/guide.md">Руководство</a> · <a href="docs/build.md">Сборка</a> · <a href="https://github.com/E1LlAS/FastClipper/issues/new/choose">Поддержка</a> · <a href="LICENSE">Лицензия</a></sub><br>
  <sub>© 2026 <a href="https://github.com/E1LlAS">Elias</a> и <a href="https://github.com/modafinil7">modafinil7</a>. Все права защищены.</sub>
</p>
