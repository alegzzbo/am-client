# AM Client · карта проекта

Начните со [спецификации](spec.md) и [правил разработки](agents.md). Практические сценарии проверки собраны в [skills.md](skills.md).

## Где менять код

| Задача | Точка входа |
| --- | --- |
| Выбор письма, кэш запросов и события | `src/App.tsx`, `src/store/useMailStore.ts` |
| Окна писем | `src/main.tsx`, `src/lib/reader.ts`, `src-tauri/src/commands/mail.rs`, `src-tauri/capabilities/reader.json` |
| Чтение, вложения и ответ | `src/components/ReadingPane.tsx`, `src/components/ComposerPane.tsx` |
| Контракт интерфейса с Rust | `src/lib/tauriApi.ts`, `src/types/mail.ts`, `src-tauri/src/commands/` |
| Хранение почты и синхронизация | `src-tauri/src/core/db/`, `src-tauri/src/core/service.rs` |
| Публикация | [История версий](CHANGELOG.md), [workflow](.github/workflows/build.yml) |

Главное окно отвечает за список и обработку уведомлений. Окно письма привязано к локальному идентификатору SQLite. Каждое окно хранит состояние редактора отдельно. Для обмена между окнами достаточно сигнала об изменении данных. Тело письма, адресатов и вложения получать через команды Tauri.

Сборка выполняется в GitHub Actions. Записывайте изменения для пользователей в раздел `[Unreleased]`. Выпускайте версию по команде «пуш» согласно [правилам разработки](agents.md).
