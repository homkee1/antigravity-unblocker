# Antigravity Unblock

Лёгкое автономное приложение на **Rust (`eframe`/`egui` + Win32 API)** для разблокировки входа в Google-аккаунт в **Google Antigravity** на Windows 10/11 — без встроенных прокси-релеев, без прав администратора, без правки `hosts`, без правил NRPT и без фоновых служб.

## Скачать готовую сборку

Скачайте `AntigravityUnblock.exe` из раздела **[Releases](https://github.com/homkee1/antigravity-unblocker/releases/latest)** (~3.1 МБ, один файл без зависимостей и без установки).

## Что делает приложение

1. **Находит Antigravity Desktop и AG CLI (`agy.exe`)** (`%LOCALAPPDATA%\Programs\Antigravity`, `Antigravity CLI`, `%USERPROFILE%\.local\bin`, `.gemini\bin`, `PATH`, `Downloads`, реестр Windows) или позволяет указать папку / `agy.exe` вручную.
2. **Снимает блокировку входа (`ineligible` → `inexigible`):**
   - За доли секунды (SIMD `memchr`) заменяет 10-байтную строковую сигнатуру `ineligible` → `inexigible` строго в нижнем регистре в `language_server.exe` и `agy.exe`, не меняя размер и секции PE;
   - Go `protojson` перестаёт распознавать `ineligibleTiers`, `AuthResult.ineligible` и `ineligible_reason` в ответе Google `loadCodeAssist` (при этом булевое поле `eligible` не затрагивается);
   - Перед изменением автоматически сохраняет резервную копию `*.orig.bak`.
3. **Лечит последствия сторонних патчеров (`AG_LS_PROXY` → `https_proxy`):**
   - Если ранее использовался другой анлокер и переименовал `https_proxy` в `AG_LS_PROXY`, возвращает заводское имя переменной `https_proxy`.
4. **Автоматический проброс системного прокси Windows (для `v2rayN` / `Clash` без TUN):**
   - Так как Go-движок `language_server.exe` не читает системный прокси из реестра Windows (`Internet Settings`), при нажатии запуска `AntigravityUnblock` автоматически подхватывает активный системный прокси Windows (или адрес, введённый вручную, например `127.0.0.1:10808`) и передаёт его процессу через `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `AGY_LLM_GATEWAY_PROXY_URL` и `--proxy-server`.
   - Для `agy.exe` в терминале под прокси без TUN достаточно задать `HTTPS_PROXY=http://127.0.0.1:PORT`.
5. **Откат в 1 клик:** кнопка «Откатить» полностью возвращает оригинальные бинарники с подписью Google LLC из `.orig.bak`.

## Использование

### Графический режим
Запустите `AntigravityUnblock.exe` двойным кликом:
- Нажмите **«Разблокировать вход»** (или **«Починить и разблокировать»**);
- При необходимости выберите свой `agy.exe` через кнопку **«agy.exe...»**;
- Оставьте включённым **«Пробрасывать системный прокси при запуске»**, если пользуетесь VPN в режиме системного прокси (без TUN).

### CLI-режим
```powershell
# Проверить Desktop, AG CLI (agy.exe) и системный прокси Windows
.\AntigravityUnblock.exe --status

# Указать нестандартный agy.exe вручную и применить патч
.\AntigravityUnblock.exe --patch --agy "C:\Tools\agy.exe"

# Перезапустить Antigravity с автоподхваченным системным прокси Windows (или своим портом)
.\AntigravityUnblock.exe --launch
.\AntigravityUnblock.exe --launch --proxy 127.0.0.1:10808

# Вернуть оригинальные бинарники из .orig.bak
.\AntigravityUnblock.exe --restore --relaunch
```

## Сборка из исходников

Требуется Rust (`x86_64-pc-windows-msvc`):

```powershell
cargo test
cargo build --release
```

Готовый статически слинкованный бинарник (без зависимости от `vcruntime140.dll`) появится в `target\release\AntigravityUnblock.exe`.
