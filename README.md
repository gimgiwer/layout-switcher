# layout-switcher

[![CI](https://github.com/gimgiwer/layout-switcher/actions/workflows/ci.yml/badge.svg)](https://github.com/gimgiwer/layout-switcher/actions/workflows/ci.yml)

Исправляет текст, набранный не в той раскладке (`ghbdtn` → `привет`): демон по сигналу перепечатывает выделение в нужной раскладке. Встроено 8 раскладок: `en`, `ru`, `uk`, `de`, `by`, `kz`, `dvorak`, `colemak`. Поддерживаются свои раскладки и циклическое переключение целей.

## Сигналы

- `SIGUSR1` — читает выделение (`wl-paste -p`), определяет исходную раскладку, перепечатывает в целевой.
- `SIGUSR2` — то же + схлопывает повторяющиеся пустые строки (PDF).

### Выбор раскладки

1. **Источник**
   - Для активных раскладок одной буквы-маркера достаточно. Это `єїґ` для `uk`, `ў` для `by`, `әғқңөұүһ` для `kz` и `ßäöü` для `de`. Если других маркеров нет, `і` указывает на `uk`.
   - Без маркеров побеждает раскладка с максимальным покрытием букв; при равенстве — первая в конфиге (`min_letter_hits` действует).
2. **Цель**
   - Вторичная → `primary` (по умолчанию `en`).
   - `primary` → первая активная вторичная.
3. **Double Press**
   - В течение двух секунд после успешного ввода выдели исходный текст или результат и нажми ещё раз. Демон переведёт исходный текст в следующую раскладку. Чтобы получить цикл `en → ru → de → en`, добавь `de` в конец списка.

## Зависимости

- `wl-paste` / `wl-copy` (wl-clipboard)
- `wtype`

Только Wayland.

## Установка

### AUR

```sh
paru -S layout-switcher
systemctl --user enable --now layout-switcher
```

### Сборка

```sh
git clone https://github.com/gimgiwer/layout-switcher
cd layout-switcher
cargo build --release
cp target/release/layout-switcher ~/.local/bin/
cp layout-switcher.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now layout-switcher
```

## Бинды (niri)

```kdl
binds {
    Mod+Shift+X { spawn "pkill" "-USR1" "layout-switcher"; }
    Mod+Ctrl+Shift+X { spawn "pkill" "-USR2" "layout-switcher"; }
}
```

## Конфиг

Автогенерируется: `~/.config/layout-switcher/config.toml`

```toml
# secondaries get translated into this one
primary = "en"

# order matters: first one wins detection ties
layouts = ["en", "ru"]

[tuning]
# fewer letters = too noisy to detect reliably
min_letter_hits = 3
# Stop reading after the first byte over the limit.
max_selection_bytes = 1048576
# Wait before Ctrl+V and before restoring the clipboard.
clipboard_delay_ms = 150
```

В списке нужны `primary` и хотя бы одна другая доступная раскладка. Демон пропускает повторения и неизвестные имена. При ошибке в TOML или отсутствии нужной пары он сообщает об ошибке и завершает работу.

Демон читает выделение и сохранённый текст буфера в пределах `max_selection_bytes`. На чтение отводится 2 секунды, на передачу текста в `wtype` или `wl-copy` — 10 секунд. При ошибке прямого ввода резервная вставка через Ctrl+V работает только с обычным текстом UTF-8. Перед вставкой и восстановлением демон проверяет содержимое буфера. Проверка и запись выполняются отдельными командами. Задержку `clipboard_delay_ms` можно задать от 0 до 2000 мс.

### Свои раскладки

`~/.config/layout-switcher/layouts/my_layout.toml`:

```toml
name = "my_layout"
# 94 chars mapped to physical QWERTY keys
keys = "..."
```

В `keys` должно быть ровно 94 символа. Демон пропускает некорректные таблицы и пишет причину в stderr. Примеры есть в `layouts/`.

## Лицензия

GPL-3.0-or-later

---

Fixes text typed in the wrong layout (`ghbdtn` → `привет`): the daemon retypes the selection in the correct layout on signal. 8 built-in layouts: `en`, `ru`, `uk`, `de`, `by`, `kz`, `dvorak`, `colemak`. Custom layouts and target cycling supported.

## Signals

- `SIGUSR1` — reads the selection (`wl-paste -p`), detects the source layout, retypes in the target one.
- `SIGUSR2` — same + collapses repeated empty lines (PDF).

### Layout selection

1. **Source**
   - One marker bypasses the threshold for an active layout. The markers are `єїґ` for `uk`, `ў` for `by`, `әғқңөұүһ` for `kz` and `ßäöü` for `de`. If there are no other markers, `і` selects `uk`.
   - Without markers, highest letter coverage wins; ties go to the first layout in the config (`min_letter_hits` applies).
2. **Target**
   - Secondary → `primary` (defaults to `en`).
   - `primary` → first active secondary.
3. **Double Press**
   - Repeat within two seconds of successful input with the original or the result selected. The daemon translates the original into the next layout. Append `de` to the default list for an `en → ru → de → en` cycle.

## Dependencies

- `wl-paste` / `wl-copy` (wl-clipboard)
- `wtype`

Wayland only.

## Install

### AUR

```sh
paru -S layout-switcher
systemctl --user enable --now layout-switcher
```

### Build

```sh
git clone https://github.com/gimgiwer/layout-switcher
cd layout-switcher
cargo build --release
cp target/release/layout-switcher ~/.local/bin/
cp layout-switcher.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now layout-switcher
```

## Binds (niri)

```kdl
binds {
    Mod+Shift+X { spawn "pkill" "-USR1" "layout-switcher"; }
    Mod+Ctrl+Shift+X { spawn "pkill" "-USR2" "layout-switcher"; }
}
```

## Config

Auto-generated at `~/.config/layout-switcher/config.toml`:

```toml
# secondaries get translated into this one
primary = "en"

# order matters: first one wins detection ties
layouts = ["en", "ru"]

[tuning]
# fewer letters = too noisy to detect reliably
min_letter_hits = 3
# Stop reading after the first byte over the limit.
max_selection_bytes = 1048576
# Wait before Ctrl+V and before restoring the clipboard.
clipboard_delay_ms = 150
```

Include `primary` and at least one other available layout. The daemon skips duplicates and unknown names. Invalid config TOML or a missing layout pair stops startup with an error.

The daemon limits both selection and saved clipboard reads to `max_selection_bytes`. Reads time out after 2 seconds. Sending text to `wtype` or `wl-copy` times out after 10 seconds. If direct input fails, Ctrl+V fallback requires a plain UTF-8 text clipboard. The daemon checks the contents before pasting and restoring. Checks and writes are separate commands. Set `clipboard_delay_ms` between 0 and 2000 ms.

### Custom layouts

`~/.config/layout-switcher/layouts/my_layout.toml`:

```toml
name = "my_layout"
# 94 chars mapped to physical QWERTY keys
keys = "..."
```

Use exactly 94 characters in `keys`. The daemon skips invalid tables and reports the reason on stderr. See `layouts/` for examples.

## License

GPL-3.0-or-later
