# Wayfix

[English](#english) | [Русский](#русский) · [Releases](https://github.com/gimgiwer/wayfix/releases/latest)

## English

Typed `ghbdtn` instead of `привет`? Select the word in an editable field and press your shortcut. The daemon reads the Wayland primary selection and types `привет` over it. On niri, Sway and Hyprland, the daemon also switches to the target layout so you can keep typing.

### Install

Wayfix was previously called `layout-switcher`. Archives through v2.0.0 use the old names. Stop the old service before starting `wayfix`. Wayfix reads `~/.config/layout-switcher` if `~/.config/wayfix` does not exist.

Run `wayfix --doctor` in your Wayland session to check the configuration, keyboard layouts, tools and protocols. It leaves your selection and clipboard alone. Check the installed version with `wayfix --version`.

The daemon reads the primary selection through ext-data-control or wlr-data-control and types through virtual-keyboard. On compositors that expose both protocols it runs without external clipboard or typing tools. The fallback tools are `wl-clipboard` and `wtype`. If the compositor lacks virtual-keyboard, the daemon skips typing and pasting because `wtype` also needs that protocol.

Download the [Linux archive](https://github.com/gimgiwer/wayfix/releases/latest) that matches `uname -m` (`x86_64` or `aarch64`). Extract it and run these commands in the extracted directory.

```sh
install -Dm755 wayfix ~/.local/bin/wayfix
install -Dm644 wayfix.service ~/.config/systemd/user/wayfix.service
systemctl --user daemon-reload
systemctl --user enable --now wayfix
```

For an existing installation, restart the service after replacing the binary.

On Arch Linux, [wayfix](https://aur.archlinux.org/packages/wayfix) builds from source. [wayfix-bin](https://aur.archlinux.org/packages/wayfix-bin) installs the prebuilt release. [wayfix-git](https://aur.archlinux.org/packages/wayfix-git) builds the latest commit on `master`. Choose one package.

```sh
paru -S wayfix
systemctl --user enable --now wayfix
```

Source builds need the development files for `libxkbcommon` and the XKB tables (`libxkbcommon`, `xkeyboard-config` and `libx11` on Arch, `libxkbcommon-dev`, `xkb-data` and `libx11-data` on Debian and Ubuntu). Run `cargo build --release --locked` in the repository. Use `target/release/wayfix` as the source in the first `install` command.

### Command line

Run `wayfix --once` from a shortcut to correct the current selection without keeping a daemon running. It exits with a nonzero status if it cannot replace the text. Direct input uses Wayland. In one-shot mode clipboard paste needs `wl-clipboard` and `wtype` so the saved clipboard can outlive the process.

These commands also work outside a Wayland session.

```sh
printf 'ghbdtn' | wayfix --convert en ru
wayfix --list-layouts
wayfix --check-config
```

The first command prints `привет`. Conversion preserves line breaks and reads up to `max_selection_bytes` of UTF-8. Use layout names from the second command. The third checks the configuration and custom tables without writing files. It reports unknown options, invalid tables and duplicate or unknown layout names. If config.toml is missing, it checks the defaults.

### Shortcuts in niri

Add these lines inside the `binds` block in `~/.config/niri/config.kdl`.

```kdl
Mod+Shift+X repeat=false { spawn "wayfix" "--selection"; }
Mod+Ctrl+Shift+X repeat=false { spawn "wayfix" "--collapse"; }
Mod+Shift+W repeat=false { spawn "wayfix" "--word"; }
Mod+Shift+L repeat=false { spawn "wayfix" "--line"; }
Mod+Shift+V repeat=false { spawn "wayfix" "--clipboard"; }
Mod+Shift+Z repeat=false { spawn "wayfix" "--undo"; }
```

- **Mod+Shift+X** corrects the selected text.
- **Mod+Ctrl+Shift+X** also replaces consecutive line breaks with a single newline. This helps with text copied from PDFs.
- **Mod+Shift+W** fixes the word before the cursor. Type `ghbdtn`, leave the cursor at the end and press the shortcut to get `привет`.
- **Mod+Shift+L** corrects the current line. The editor decides where Home and Shift+End land. Lines with tabs or line breaks are skipped.
- **Mod+Shift+V** converts plain text in the clipboard. It leaves the editor and keyboard layout alone. This command replaces the copied text and has no undo.
- **Mod+Shift+Z** undoes the last correction and restores the previous keyboard layout if the daemon switched it. Keep the cursor just after the corrected text.

Run `wayfix --status` to see the daemon PID, version, compositor, layouts and undo availability. The commands above talk to the daemon on the current display. Existing USR1 and USR2 shortcuts still work.

Word, line and undo commands need a window the daemon can identify on niri, Sway or Hyprland. They skip known terminals. The editor must support Ctrl+Shift+Left and publish its selection to Wayland. Word boundaries depend on the editor.

The daemon keeps one correction in memory for 30 seconds. Undo works once for a single line of up to 256 characters without tabs. It checks the current window and the text before the cursor. Switching windows, reloading settings or trying to undo clears the record. The daemon subscribes to compositor events while it holds a correction. If the event stream drops, it discards the record.

To show desktop notifications for failed corrections, install `notify-send` and set `notify_errors = true` under `[system]`. Errors always go to the journal.

If the shortcut does nothing, check `journalctl --user -u wayfix -n 30`. By default, the daemon skips words shorter than three letters unless it finds a marker.

### Choose layouts

On first launch the daemon creates `~/.config/wayfix/config.toml`. Changes take effect on the next shortcut. If the file fails validation, the daemon keeps the last working settings. Run `systemctl --user reload wayfix` to reload the file and custom tables immediately.

```toml
primary = "en"
layouts = ["en", "ru"]

[system]
backend = "auto"
sync_layouts = true
switch_after_replace = true
notify_errors = false
exclude_apps = []
terminal_apps = []
terminal_paste = "ctrl-shift-v"

[tuning]
min_letter_hits = 3
max_selection_bytes = 1048576
paste = false
clipboard_delay_ms = 150
```

On niri, Sway and Hyprland, set `exclude_apps = ["org.keepassxc.KeePassXC"]` to skip an application. Use its Wayland app ID or Hyprland class. Matching ignores case. If exclusions are configured and the daemon cannot identify the application, it skips the replacement. Add terminal IDs to `terminal_apps` and choose `"ctrl-v"` or `"ctrl-shift-v"` for `terminal_paste`.

Only one daemon can run per Wayland display. A second exits with code 73. If the compositor restarts with new socket paths, update the service environment and restart the service.

Each shortcut reads the current keyboard settings. On niri the daemon talks directly to `NIRI_SOCKET`. Sway uses `swaymsg` and the first keyboard with multiple layouts. Hyprland uses `hyprctl` and the main keyboard. If the query fails or fewer than two layouts are recognised, the daemon uses `layouts` from the file.

Plasma 6 (`"kde"`) uses `busctl` to read and switch layouts over D-Bus. GNOME (`"gnome"`) reads the configured XKB sources with `gsettings`, skips IBus and leaves the active source alone. Both backends detect the desktop through `XDG_CURRENT_DESKTOP`. Reading the layout list does not grant access to the selection or virtual keyboard. In our nested tests, KWin 6.8.4 exposed selection access but no virtual keyboard. GNOME Shell 51.2 exposed neither data-control nor virtual-keyboard. Text replacement failed in both sessions.

- Set `backend` to `"niri"`, `"sway"`, `"hyprland"`, `"kde"` or `"gnome"` to select a compositor. Use `"manual"` to disable all compositor queries and switching.
- Set `sync_layouts = false` to keep your own list and order. Older files with a custom list and no `[system]` section keep that order.
- Set `switch_after_replace = false` to leave the keyboard layout unchanged.

If `primary` is missing from the system list, the first recognised layout takes its place. The daemon converts text from `primary` to the first other layout in the list. All other layouts convert back to `primary`. With sync off, try German by setting `layouts = ["en", "ru", "de"]`. Select the result or the original and press the shortcut again within two seconds. Each press converts the original text to the next layout.

### Where the key mappings come from

Native builds read the system tables through `libxkbcommon` when a layout is first used. Static Linux archives include tables generated at build time. Neither build needs `xkbcli`. You can use XKB names such as `fr` and `ru(phonetic)`. If XKB has no usable table, the daemon has fallback tables for `en`, `ru`, `uk`, `de`, `by`, `kz`, `dvorak` and `colemak`.

The daemon reads the first four levels of each key, usually plain, Shift, AltGr and Shift+AltGr. For example, French `æ` and `Æ` map to German `@` and `Ω`. A missing target symbol leaves the original character unchanged. For example, US `=e` becomes German `é` through the acute dead key. The daemon uses two-key sequences from the en_US.UTF-8 Compose table. It prefers a direct key when several sequences produce the same character.

Custom tables take priority. Copy a [layout file](layouts/) to `~/.config/wayfix/layouts/` and edit its `keys` string. Keep the 94 positions in the same order. Custom tables cover plain and Shift only. To add a new name, set `name`, add it to `layouts` and set `sync_layouts = false`.

The daemon skips unknown names and duplicates. It needs an active `primary` and at least one other layout.

### How detection works

A single marker identifies an active layout regardless of `min_letter_hits`.

| Layout | Markers |
| --- | --- |
| Ukrainian | `є ї ґ` |
| Belarusian | `ў` |
| Kazakh | `ә ғ қ ң ө ұ ү һ` |
| German | `ß ä ö ü` |

If no other marker matches, `і` selects Ukrainian when active. Otherwise the daemon counts matching letters for each layout. The highest count wins if it reaches `min_letter_hits`. On a tie, the active layout wins if it is among the tied layouts. Otherwise the first match in the list wins. This matters for English, Dvorak and Colemak because they share an alphabet.

### Clipboard fallback

XWayland apps can read virtual keys as digits. On niri with xwayland-satellite, Sway and Hyprland, the daemon automatically pastes into these windows instead. Native Wayland apps still use direct input by default.

Set `paste = true` to paste via Ctrl+V. In recognised terminals the daemon uses Ctrl+Shift+V and always pastes text containing tabs or line breaks. On niri, Sway and Hyprland it checks the focused window before sending input. The native daemon can use an empty clipboard or restore plain UTF-8 text. If the clipboard offers a single image in several formats, the daemon keeps the PNG in memory (up to 64 MiB) and restores it as PNG. During a paste the daemon restores HTML, RTF and their plain text versions byte for byte if their combined size fits `max_selection_bytes`. It skips unsupported combinations and images without a PNG version. It checks the clipboard before pasting and again before restoring the saved text. Another app can still change the clipboard between a check and a write.

`clipboard_delay_ms` sets the delay before pasting (0–2000 ms). `max_selection_bytes` limits both the selection and the saved clipboard text. On XWayland the daemon restores the clipboard 45 ms after sending UTF8_STRING to the bridge. It waits up to three seconds for the transfer. Reads time out after two seconds. Sending text to `wtype` or `wl-copy` times out after ten.

### Integration tests

Build with `cargo build --release --locked`. Run `python tests/wayland.py target/release/wayfix sway` or replace `sway` with `niri`. The test starts Cage in headless mode, checks text and layout changes in GTK, then restarts the nested compositor with a stable IPC symlink. Add `--count 2000` for a longer run. It needs Cage, the selected compositor, Python 3.10 or newer, PyGObject, GTK 4, dbus-run-session, wl-clipboard and wtype. Only the test harness uses wtype.

Run `python tests/wayland.py target/release/wayfix xwayland` to check text replacement in Electron under niri. This test also needs xwayland-satellite, Xwayland, Electron and wl-clipboard. It checks an empty clipboard, saved text and a PNG image.

### License

Licensed under the GNU General Public License v3.0 or later ([LICENSE](LICENSE)). Alternative or commercial licensing terms are available upon request for portions owned by the project author. Please contact [gimgiwer](https://github.com/gimgiwer).

## Русский

Набрал `ghbdtn` вместо `привет`? Выдели слово в поле ввода и нажми сочетание клавиш. Демон прочитает выделение Wayland и напечатает поверх него `привет`. В niri, Sway и Hyprland демон заодно переключит раскладку, чтобы можно было сразу продолжить писать.

### Установка

Раньше Wayfix назывался `layout-switcher`. В архивах до v2.0.0 включительно файлы носят старые имена. Перед запуском `wayfix` останови старую службу. Если каталога `~/.config/wayfix` нет, Wayfix читает настройки из `~/.config/layout-switcher`.

В сеансе Wayland выполни `wayfix --doctor`. Команда проверит конфиг, раскладки, утилиты и протоколы. Выделение и буфер обмена она не читает. Узнать установленную версию можно через `wayfix --version`.

Демон читает выделение через ext-data-control или wlr-data-control и вводит текст через virtual-keyboard. Если композитор поддерживает эти протоколы, дополнительные утилиты для выделения и ввода не нужны. Запасной вариант — `wl-clipboard` и `wtype`. Если композитор не предоставляет virtual-keyboard, демон пропускает ввод и вставку, поскольку `wtype` тоже нужен этот протокол.

Выполни `uname -m` и скачай [архив для своей архитектуры](https://github.com/gimgiwer/wayfix/releases/latest) (`x86_64` или `aarch64`). Распакуй его и выполни команды в каталоге с распакованными файлами.

```sh
install -Dm755 wayfix ~/.local/bin/wayfix
install -Dm644 wayfix.service ~/.config/systemd/user/wayfix.service
systemctl --user daemon-reload
systemctl --user enable --now wayfix
```

Если демон уже работал, перезапусти службу после замены файла.

В Arch Linux пакет [wayfix](https://aur.archlinux.org/packages/wayfix) собирается из исходников. Пакет [wayfix-bin](https://aur.archlinux.org/packages/wayfix-bin) устанавливает готовую сборку. [wayfix-git](https://aur.archlinux.org/packages/wayfix-git) собирает последнюю версию из ветки `master`. Выбери один из трёх пакетов.

```sh
paru -S wayfix
systemctl --user enable --now wayfix
```

Для сборки из исходников установи `libxkbcommon`, `xkeyboard-config` и `libx11` в Arch или `libxkbcommon-dev`, `xkb-data` и `libx11-data` в Debian и Ubuntu. Выполни `cargo build --release --locked` в каталоге репозитория. В первой команде `install` укажи `target/release/wayfix` как исходный файл.

### Командная строка

Если не хочешь держать демон в фоне, назначь на сочетание клавиш `wayfix --once`. Команда исправит выделение и завершится. Если заменить текст не удалось, код выхода будет ненулевым. Прямой ввод работает через Wayland. Для вставки через буфер в этом режиме нужны `wl-clipboard` и `wtype`, чтобы после выхода программы прежний текст остался в буфере.

Эти команды работают и вне сеанса Wayland.

```sh
printf 'ghbdtn' | wayfix --convert en ru
wayfix --list-layouts
wayfix --check-config
```

Первая команда выведет `привет`. Она сохраняет переносы строк и принимает текст в UTF-8 размером до `max_selection_bytes` байт. Имена раскладок можно посмотреть второй командой. Третья проверит конфиг и пользовательские таблицы без записи на диск. Она сообщит об опечатках в настройках, ошибках в таблицах, повторах и неизвестных раскладках. Если config.toml ещё нет, команда проверит настройки по умолчанию.

### Сочетания клавиш в niri

Добавь эти строки в блок `binds` файла `~/.config/niri/config.kdl`.

```kdl
Mod+Shift+X repeat=false { spawn "wayfix" "--selection"; }
Mod+Ctrl+Shift+X repeat=false { spawn "wayfix" "--collapse"; }
Mod+Shift+W repeat=false { spawn "wayfix" "--word"; }
Mod+Shift+L repeat=false { spawn "wayfix" "--line"; }
Mod+Shift+V repeat=false { spawn "wayfix" "--clipboard"; }
Mod+Shift+Z repeat=false { spawn "wayfix" "--undo"; }
```

- **Mod+Shift+X** исправляет выделенный текст.
- **Mod+Ctrl+Shift+X** заодно заменяет несколько переносов строки подряд одним. Это удобно для текста из PDF.
- **Mod+Shift+W** исправляет слово перед курсором. Набери `ghbdtn` и нажми сочетание, не выделяя слово. Получится `привет`.
- **Mod+Shift+L** исправляет текущую строку. Её границы зависят от того, как редактор обрабатывает Home и Shift+End. Строки с табуляцией или переносами демон пропускает.
- **Mod+Shift+V** исправляет обычный текст в буфере обмена. В окне ничего не меняется, раскладка остаётся прежней. Отменить замену в буфере нельзя.
- **Mod+Shift+Z** отменяет последнее исправление и возвращает прежнюю раскладку, если демон её переключил. Оставь курсор сразу после исправленного текста.

Команда `wayfix --status` покажет PID и версию демона, композитор, список раскладок, активную раскладку и доступность отмены. Все сочетания выше обращаются к демону текущего дисплея. Старые сочетания с USR1 и USR2 тоже работают.

Исправление слова, строки и отмена работают в niri, Sway и Hyprland, если демон видит активное окно. В знакомых ему терминалах команды отключены. Редактор должен поддерживать Ctrl+Shift+Left и передавать выделение в Wayland. Границы слова определяет сам редактор.

Демон помнит одно исправление в течение 30 секунд и ничего не записывает на диск. Отменить можно замену в одной строке до 256 символов без табуляции. Перед отменой демон сверяет окно и текст перед курсором. При смене окна, перезагрузке настроек или попытке отмены он забывает исправление. Пока запись хранится в памяти, демон получает события смены фокуса от композитора. При разрыве соединения он забывает исправление.

Ошибки всегда попадают в журнал. Чтобы ещё и получать уведомления, установи `notify-send` и задай `notify_errors = true` в разделе `[system]`.

Если ничего не происходит, посмотри журнал службы командой `journalctl --user -u wayfix -n 30`. По умолчанию демон пропускает слова короче трёх букв, если в них нет букв-маркеров.

### Выбор раскладок

При первом запуске демон создаёт `~/.config/wayfix/config.toml`. Демон подхватит изменения при следующем нажатии сочетания клавиш. Если файл не прошёл проверку, останутся прежние настройки. Чтобы сразу перечитать конфиг и пользовательские таблицы, выполни `systemctl --user reload wayfix`.

```toml
primary = "en"
layouts = ["en", "ru"]

[system]
backend = "auto"
sync_layouts = true
switch_after_replace = true
notify_errors = false
exclude_apps = []
terminal_apps = []
terminal_paste = "ctrl-shift-v"

[tuning]
min_letter_hits = 3
max_selection_bytes = 1048576
paste = false
clipboard_delay_ms = 150
```

В niri, Sway и Hyprland можно исключить приложение, например `exclude_apps = ["org.keepassxc.KeePassXC"]`. Укажи Wayland app ID или класс окна Hyprland. Регистр букв не важен. Если список исключений непустой и приложение определить не удалось, демон пропустит замену. В `terminal_apps` можно добавить идентификаторы терминалов. Для вставки в терминалах выбери `terminal_paste = "ctrl-v"` или `"ctrl-shift-v"`.

На одном дисплее Wayland работает один демон. Второй экземпляр завершится с кодом 73. Если после перезапуска композитора изменились пути сокетов, обнови окружение службы и перезапусти её.

При каждом нажатии демон запрашивает раскладки у композитора. С niri он общается напрямую через `NIRI_SOCKET`. В Sway он через `swaymsg` выбирает первую клавиатуру с несколькими раскладками, в Hyprland через `hyprctl` — основную. Если запрос не удался или удалось распознать меньше двух раскладок, демон берёт список `layouts` из файла.

В Plasma 6 (`"kde"`) демон читает и переключает раскладки через D-Bus с помощью `busctl`. В GNOME (`"gnome"`) он читает список источников XKB через `gsettings`, пропускает IBus и оставляет текущую раскладку как есть. Окружение определяется по `XDG_CURRENT_DESKTOP`. Даже когда список раскладок доступен, композитор может запретить чтение выделения или виртуальный ввод. В наших тестах KWin 6.8.4 разрешил чтение выделения, но не предоставил виртуальную клавиатуру. В GNOME Shell 51.2 были недоступны оба протокола, data-control и virtual-keyboard. В этих сеансах замена текста не работала.

- Чтобы выбрать композитор вручную, укажи `"niri"`, `"sway"`, `"hyprland"`, `"kde"` или `"gnome"` в `backend`. Значение `"manual"` отключает запросы к композитору и переключение клавиатуры.
- Если нужен свой порядок, задай `sync_layouts = false`. Старый конфиг с нестандартным списком и без раздела `[system]` сохраняет этот порядок.
- Если после исправления текста нужно оставить текущую раскладку, задай `switch_after_replace = false`.

Если в системном списке нет `primary`, основной становится первая распознанная раскладка. Для текста в основной раскладке (`primary`) демон выбирает первую другую раскладку из списка. Из всех остальных он переводит текст обратно в основную. Чтобы попробовать ещё и немецкую, отключи синхронизацию списка и укажи `layouts = ["en", "ru", "de"]`. Выдели результат или исходный текст и нажми сочетание ещё раз в течение двух секунд. С каждым нажатием демон заново набирает исходный текст в следующей раскладке.

### Откуда берутся раскладки

При обычной сборке демон загружает системную таблицу через `libxkbcommon`, когда раскладка впервые понадобится. В статические сборки для Linux таблицы входят сразу. Устанавливать `xkbcli` не нужно. Можно указывать имена XKB, например `fr` и `ru(phonetic)`. Если таблицу XKB загрузить не удалось, для `en`, `ru`, `uk`, `de`, `by`, `kz`, `dvorak` и `colemak` есть резервные таблицы.

Демон читает первые четыре уровня каждой клавиши. Обычно это нажатие без модификаторов, с Shift, с AltGr и с Shift+AltGr. Например, французские `æ` и `Æ` на немецкой раскладке дают `@` и `Ω`. Если в целевой раскладке на этом уровне нет символа, исходный символ останется на месте. Например, английское `=e` на немецкой раскладке даёт `é` через мёртвую клавишу ударения. Демон учитывает пары клавиш из таблицы Compose для en_US.UTF-8. Если символ можно набрать одной клавишей, этот вариант имеет приоритет.

У пользовательских таблиц высший приоритет. Скопируй [файл раскладки](layouts/) в `~/.config/wayfix/layouts/` и измени строку `keys`. Сохрани порядок всех 94 позиций. В этом формате доступны символы с Shift и без него. Чтобы добавить новую раскладку, задай ей `name`, добавь это имя в `layouts` и укажи `sync_layouts = false`.

Демон пропускает повторы и неизвестные имена. Для запуска нужны основная раскладка и хотя бы одна дополнительная.

### Как демон распознаёт раскладку

Для активной раскладки достаточно одной буквы-маркера. Порог `min_letter_hits` в этом случае не действует.

| Раскладка | Буквы-маркеры |
| --- | --- |
| Украинская | `є ї ґ` |
| Белорусская | `ў` |
| Казахская | `ә ғ қ ң ө ұ ү һ` |
| Немецкая | `ß ä ö ü` |

Если других маркеров нет, буква `і` указывает на украинскую раскладку, когда та включена. В остальных случаях демон выбирает раскладку, в которой нашлось больше всего букв из выделения. Их должно быть не меньше `min_letter_hits`. При равенстве демон предпочитает текущую раскладку, если она среди лидеров. Иначе выбирает первую из них по списку. Это особенно важно для английской, Dvorak и Colemak, у которых общий алфавит.

### Вставка через буфер обмена

Приложения в XWayland иногда печатают цифры вместо букв. В niri с xwayland-satellite, Sway и Hyprland демон распознаёт такие окна и вставляет текст через буфер. В приложениях Wayland по умолчанию остаётся прямой ввод.

Чтобы вставлять текст через Ctrl+V, задай `paste = true`. В знакомых демону терминалах он использует Ctrl+Shift+V и всегда вставляет текст с табуляцией или переносами строк через буфер. В niri, Sway и Hyprland перед вводом демон проверяет, какое окно в фокусе. Демон работает с пустым буфером и восстанавливает обычный текст UTF-8. Если картинка доступна в нескольких форматах, демон сохраняет в памяти PNG до 64 МиБ и возвращает его в буфер в этом формате. После вставки демон восстанавливает HTML, RTF и их текстовые версии, если вместе они помещаются в `max_selection_bytes`. Если PNG недоступен или в буфере есть неподдерживаемые форматы, демон пропустит замену. Перед вставкой и перед восстановлением прежнего текста демон проверяет содержимое буфера. Между проверкой и записью другое приложение всё ещё может изменить буфер.

`clipboard_delay_ms` задаёт задержку перед вставкой от 0 до 2000 мс. `max_selection_bytes` ограничивает размер выделения и сохраняемого текста из буфера. В XWayland демон восстанавливает буфер через 45 мс после передачи UTF8_STRING. На ожидание передачи он отводит до трёх секунд. На чтение отводится две секунды, на передачу текста в `wtype` или `wl-copy` — десять.

### Интеграционные тесты

Собери программу командой `cargo build --release --locked`. Запусти `python tests/wayland.py target/release/wayfix sway` или замени `sway` на `niri`. Тест запускает Cage без физического дисплея, проверяет текст и раскладку в GTK, затем перезапускает вложенный композитор. Путь к IPC остаётся прежним благодаря символьной ссылке. Для длинного прогона добавь `--count 2000`. Понадобятся Cage, выбранный композитор, Python 3.10 или новее, PyGObject, GTK 4, dbus-run-session, wl-clipboard и wtype. Во время теста доступ к wtype есть только у стенда.

Команда `python tests/wayland.py target/release/wayfix xwayland` проверяет замену текста в Electron под niri с пустым буфером, текстом и картинкой PNG. Дополнительно нужны xwayland-satellite, Xwayland, Electron и wl-clipboard.

### Лицензия

Распространяется под лицензией GNU General Public License v3.0 или более поздней версии ([LICENSE](LICENSE)). Для частей, принадлежащих автору проекта, по запросу доступны альтернативные или коммерческие условия лицензирования — свяжитесь с [gimgiwer](https://github.com/gimgiwer).
