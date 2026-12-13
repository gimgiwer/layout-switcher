# layout-switcher

[English](#english) | [Русский](#русский) · [Releases](https://github.com/gimgiwer/layout-switcher/releases/latest)

## English

Typed `ghbdtn` instead of `привет`? Select the word in an editable field and press your shortcut. The daemon reads the Wayland primary selection and types `привет` over it. On niri, Sway and Hyprland, the daemon also switches to the target layout so you can keep typing.

### Install

You need Wayland, `wl-clipboard` and `wtype`. Your compositor must support virtual keyboards and primary selection.

Download the [Linux archive](https://github.com/gimgiwer/layout-switcher/releases/latest) that matches `uname -m` (`x86_64` or `aarch64`). Extract it and run these commands in the extracted directory.

```sh
install -Dm755 layout-switcher ~/.local/bin/layout-switcher
install -Dm644 layout-switcher.service ~/.config/systemd/user/layout-switcher.service
systemctl --user daemon-reload
systemctl --user enable --now layout-switcher
```

For an existing installation, restart the service after replacing the binary.

On Arch Linux, you can also install the [AUR package](https://aur.archlinux.org/packages/layout-switcher).

```sh
paru -S layout-switcher
systemctl --user enable --now layout-switcher
```

To build from source, run `cargo build --release --locked` in the repository. Use `target/release/layout-switcher` as the source in the first `install` command.

### Shortcuts in niri

Add these lines inside the `binds` block in `~/.config/niri/config.kdl`.

```kdl
Mod+Shift+X { spawn "pkill" "-USR1" "-x" "layout-switcher"; }
Mod+Ctrl+Shift+X { spawn "pkill" "-USR2" "-x" "layout-switcher"; }
```

- **Mod+Shift+X** corrects the selected text.
- **Mod+Ctrl+Shift+X** also replaces consecutive line breaks with a single newline. This helps with text copied from PDFs.

If the shortcut does nothing, check `journalctl --user -u layout-switcher -n 30`. By default, the daemon skips words shorter than three letters unless it finds a marker.

### Choose layouts

On first launch the daemon creates `~/.config/layout-switcher/config.toml`. Run `systemctl --user restart layout-switcher` after editing it.

```toml
primary = "en"
layouts = ["en", "ru"]

[system]
backend = "auto"
sync_layouts = true
switch_after_replace = true

[tuning]
min_letter_hits = 3
max_selection_bytes = 1048576
clipboard_delay_ms = 150
```

Each shortcut reads the current keyboard settings. On niri the daemon talks directly to `NIRI_SOCKET`. Sway uses `swaymsg` and the first keyboard with multiple layouts. Hyprland uses `hyprctl` and the main keyboard. If the query fails or fewer than two layouts are recognised, the daemon uses `layouts` from the file.

- Set `backend` to `"niri"`, `"sway"` or `"hyprland"` to select a compositor. Use `"manual"` to disable all compositor queries and switching.
- Set `sync_layouts = false` to keep your own list and order. Older files with a custom list and no `[system]` section keep that order.
- Set `switch_after_replace = false` to leave the keyboard layout unchanged.

If `primary` is missing from the system list, the first recognised layout takes its place. The daemon converts text from `primary` to the first other layout in the list. All other layouts convert back to `primary`. With sync off, try German by setting `layouts = ["en", "ru", "de"]`. Select the result or the original and press the shortcut again within two seconds. Each press converts the original text to the next layout.

Built-in layouts are `en`, `ru`, `uk`, `de`, `by`, `kz`, `dvorak` and `colemak`. To add your own, copy a [layout file](layouts/) to `~/.config/layout-switcher/layouts/`, change its `name` and add that name to `layouts`. Keep all 94 characters in `keys` in physical QWERTY key order.

For additional layouts such as `fr` or `ru(phonetic)`, install `xkbcli` and the XKB data files. The daemon caches the plain and Shift levels. It leaves unmapped characters unchanged. AltGr and dead-key sequences are unsupported.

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

If direct typing fails, the daemon can paste with Ctrl+V when the clipboard holds only plain UTF-8 text. It checks the clipboard before pasting and again before restoring the saved text. Another app can still change the clipboard between a check and a write.

`clipboard_delay_ms` sets the wait before each step (0–2000 ms). `max_selection_bytes` limits both the selection and the saved clipboard text. Reads time out after two seconds. Sending text to `wtype` or `wl-copy` times out after ten.

## Русский

Набрал `ghbdtn` вместо `привет`? Выдели слово в поле ввода и нажми сочетание клавиш. Демон прочитает выделение Wayland и напечатает поверх него `привет`. В niri, Sway и Hyprland демон заодно переключит раскладку, чтобы можно было сразу продолжить писать.

### Установка

Понадобятся Wayland, `wl-clipboard` и `wtype`. Композитор должен поддерживать виртуальную клавиатуру и первичное выделение.

Выполни `uname -m` и скачай [архив для своей архитектуры](https://github.com/gimgiwer/layout-switcher/releases/latest) (`x86_64` или `aarch64`). Распакуй его и выполни команды в каталоге с распакованными файлами.

```sh
install -Dm755 layout-switcher ~/.local/bin/layout-switcher
install -Dm644 layout-switcher.service ~/.config/systemd/user/layout-switcher.service
systemctl --user daemon-reload
systemctl --user enable --now layout-switcher
```

Если демон уже работал, перезапусти службу после замены файла.

В Arch Linux можно установить [пакет из AUR](https://aur.archlinux.org/packages/layout-switcher).

```sh
paru -S layout-switcher
systemctl --user enable --now layout-switcher
```

Для сборки из исходников выполни `cargo build --release --locked` в каталоге репозитория. В первой команде `install` укажи `target/release/layout-switcher` как исходный файл.

### Сочетания клавиш в niri

Добавь эти строки в блок `binds` файла `~/.config/niri/config.kdl`.

```kdl
Mod+Shift+X { spawn "pkill" "-USR1" "-x" "layout-switcher"; }
Mod+Ctrl+Shift+X { spawn "pkill" "-USR2" "-x" "layout-switcher"; }
```

- **Mod+Shift+X** исправляет выделенный текст.
- **Mod+Ctrl+Shift+X** заодно заменяет несколько переносов строки подряд одним. Это удобно для текста из PDF.

Если ничего не происходит, посмотри журнал службы командой `journalctl --user -u layout-switcher -n 30`. По умолчанию демон пропускает слова короче трёх букв, если в них нет букв-маркеров.

### Выбор раскладок

При первом запуске демон создаёт `~/.config/layout-switcher/config.toml`. После правки перезапусти службу командой `systemctl --user restart layout-switcher`.

```toml
primary = "en"
layouts = ["en", "ru"]

[system]
backend = "auto"
sync_layouts = true
switch_after_replace = true

[tuning]
min_letter_hits = 3
max_selection_bytes = 1048576
clipboard_delay_ms = 150
```

При каждом нажатии демон запрашивает раскладки у композитора. С niri он общается напрямую через `NIRI_SOCKET`. В Sway он через `swaymsg` выбирает первую клавиатуру с несколькими раскладками, в Hyprland через `hyprctl` — основную. Если запрос не удался или удалось распознать меньше двух раскладок, демон берёт список `layouts` из файла.

- Чтобы выбрать композитор вручную, укажи `"niri"`, `"sway"` или `"hyprland"` в `backend`. Значение `"manual"` отключает запросы к композитору и переключение клавиатуры.
- Если нужен свой порядок, задай `sync_layouts = false`. Старый конфиг с нестандартным списком и без раздела `[system]` сохраняет этот порядок.
- Если после исправления текста нужно оставить текущую раскладку, задай `switch_after_replace = false`.

Если в системном списке нет `primary`, основной становится первая распознанная раскладка. Для текста в основной раскладке (`primary`) демон выбирает первую другую раскладку из списка. Из всех остальных он переводит текст обратно в основную. Чтобы попробовать ещё и немецкую, отключи синхронизацию списка и укажи `layouts = ["en", "ru", "de"]`. Выдели результат или исходный текст и нажми сочетание ещё раз в течение двух секунд. С каждым нажатием демон заново набирает исходный текст в следующей раскладке.

Встроенные раскладки — `en`, `ru`, `uk`, `de`, `by`, `kz`, `dvorak` и `colemak`. Чтобы добавить свою, скопируй [файл раскладки](layouts/) в `~/.config/layout-switcher/layouts/`, измени `name` и добавь это имя в список `layouts`. В строке `keys` сохрани все 94 символа в порядке физических клавиш QWERTY.

Для дополнительных раскладок вроде `fr` и `ru(phonetic)` понадобятся `xkbcli` и файлы данных XKB. Демон запоминает символы с Shift и без него. Неизвестные символы остаются как есть. Комбинации с AltGr и составные символы через мёртвые клавиши не поддерживаются.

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

Если прямой ввод не сработал, демон может вставить результат через Ctrl+V. Для этого в буфере должен быть только обычный текст UTF-8. Перед вставкой и перед восстановлением прежнего текста демон проверяет содержимое буфера. Между проверкой и записью другое приложение всё ещё может изменить буфер.

`clipboard_delay_ms` задаёт задержку перед каждым из этих действий от 0 до 2000 мс. `max_selection_bytes` ограничивает размер выделения и сохраняемого текста из буфера. На чтение отводится две секунды, на передачу текста в `wtype` или `wl-copy` — десять.
