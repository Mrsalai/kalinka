fn dlss_status(s: &str) -> Option<String> {
    let (main, cap) = match s.split_once(". ") {
        Some((main, tail)) => {
            let (asked, limit) = tail.strip_suffix('.')?.split_once(" requested, cap ")?;
            (main, format!(" Запрошено {asked}, предел {limit}."))
        }
        None => (s.strip_suffix('.')?, String::new()),
    };
    let status = if main == "DLSS: taken at the title's next present" {
        "DLSS включится со следующего кадра.".to_owned()
    } else {
        let (mode, detail) = main.strip_prefix("DLSS ")?.split_once(" configured, ")?;
        if detail == "waiting for samples" {
            format!("DLSS {mode} настроен. Ждём данные о кадрах.")
        } else {
            let average = detail.strip_prefix("recent average ")?;
            format!("DLSS {mode} настроен. В среднем {average}.")
        }
    };
    Some(status + &cap)
}

// Only translate complete UI messages. Keep paths, versions and driver details intact.
fn status_text(s: &str) -> Option<String> {
    if let Some((base, limit)) = s.split_once(" Its most is ") {
        return Some(format!("{} Предел {}.", display_ru(base.to_owned()), limit.strip_suffix('.')?));
    }
    if let Some(body) = s.strip_prefix("Intel XeSS ") {
        let (mode, tail) = body.split_once(" (chosen at startup)")?;
        let limit = tail.strip_prefix(" (").and_then(|v| v.split_once("x requested; Intel caps XeSS FG at "))
            .and_then(|(req, v)| Some(format!(" {}x из {}x.", v.split_once("x on non-Intel")?.0, req)))
            .unwrap_or_default();
        return Some(if mode == "frame generation is on" {
            format!("XeSS FG включён при запуске. Ждём кадры апскейлера.{limit}")
        } else {
            format!("XeSS FG {} включён при запуске.{limit}", mode.strip_suffix(" generates")?)
        });
    }
    for (pattern, translation) in [
        ("NVIDIA Reflex 2 (NGX) | {} us GPU | input age {} ms | {} deg", "Reflex 2 (NGX) | GPU {} мкс | ввод {} мс | {} град."),
        ("Active: HDR10 (paper white {} nits).", "HDR10 активен. Яркость белого {} нит."),
        ("Active ({} upscalings, {} SR fallbacks).", "Активно. Масштабирований {}, возвратов к SR {}."),
        ("Off (DLSS filter: {}).", "Выкл. Фильтр DLSS ({})."),
        ("Alerts dismissed with {} for this session.", "Уведомления скрыты клавишей {} до конца сеанса."),
        ("Limiter bar hidden with {}; press it again to show.", "Панель скрыта клавишей {}. Нажмите ещё раз для показа."),
        ("DLSS error {}.", "Ошибка DLSS {}."),
        ("Not there: {}.", "Недоступно. {}."),
        ("{} not there: {}.", "{} недоступно. {}."),
        ("{} failed: {}.", "Ошибка {}. {}."),
        ("{} on DLSS's picture ({}).", "{} для изображения DLSS ({})."),
        ("{} on DLSS's picture.", "{} для изображения DLSS."),
        ("FSR {} answers.", "FSR {} отвечает."),
        ("XeSS {} answers.", "XeSS {} отвечает."),
        ("FSR generates {} to each frame ({}x), by {}.", "FSR добавляет {} на кадр ({}x), версия {}."),
        ("Active at {}% resolution. Pending {}% resolution.", "Активно {}% разрешения. Ожидается {}%."),
        ("Active at {}% resolution.", "Активно {}% разрешения."),
        ("{}. Restart to retry.", "{}. Перезапустите для повтора."),
        ("Cleared {} (saved {}).", "Назначение снято. {} (сохранено в {})."),
        ("Cleared {}, could not save ({}).", "Назначение снято. {}. Ошибка сохранения ({})."),
        ("Bound {} -> {} ({}).", "Назначено {} -> {} ({})."),
        ("Could not bind {} -> {} ({}).", "Не удалось назначить {} -> {} ({})."),
        ("Could not save bindings.ini ({}).", "Не удалось сохранить bindings.ini ({})."),
        ("Reset controls to defaults ({}).", "Управление сброшено ({})."),
        ("Could not reset bindings.ini ({}).", "Не удалось сбросить bindings.ini ({})."),
        ("Fixed by {} in the environment: not changed here.", "Задано переменной {}. Здесь изменить нельзя."),
        ("Prompts -> {} (next start, {})", "Значки -> {} (после перезапуска, {})"),
        ("{} -> {} ({})", "{} -> {} ({})"),
    ] {
        let mut parts = pattern.split("{}");
        let Some(mut tail) = s.strip_prefix(parts.next()?) else { continue };
        let mut values = Vec::new();
        let mut parts = parts.peekable();
        while let Some(end) = parts.next() {
            let pair = if parts.peek().is_none() {
                tail.strip_suffix(end).map(|value| (value, ""))
            } else {
                tail.split_once(end)
            };
            let Some((value, rest)) = pair else { break };
            if value.is_empty() { break; }
            values.push(translate(value));
            tail = rest;
        }
        if tail.is_empty() && values.len() == translation.matches("{}").count() {
            let mut chunks = translation.split("{}");
            let mut out = chunks.next()?.to_owned();
            for value in values {
                out.push_str(value);
                out.push_str(chunks.next()?);
            }
            return Some(out);
        }
    }
    None
}

pub(super) fn display(s: String) -> String {
    if !matches!(larp_core::i18n::language(), "ru" | "en")
        && let Some(prefix) = s.strip_suffix(" configured, waiting for samples.")
        && prefix.starts_with("DLSS ") {
        return format!("{prefix}: {}", larp_core::i18n::text("notice.dlss"));
    }
    if larp_core::i18n::language() != "ru" {
        return s;
    }
    display_ru(s)
}

fn display_ru(s: String) -> String {
    if s.starts_with("DLSS") && let Some(status) = dlss_status(&s) {
        return status;
    }
    for (prefix, label) in [("default (", "авто"), ("title (", "игра")] {
        if let Some(v) = s.strip_prefix(prefix).and_then(|v| v.strip_suffix(')')) {
            return format!("{label} ({})", translate(v));
        }
    }
    if let Some(v) = s.strip_suffix(" deg").filter(|v| !v.contains(' ')) {
        return format!("{v} град.");
    }
    if let Some(v) = s.strip_prefix("< ").and_then(|v| v.strip_suffix(" >")) {
        return format!("< {} >", display_ru(v.to_owned()));
    }
    if let Some(v) = s.strip_prefix("File: ") {
        return format!("Файл: {v}");
    }
    if let Some(v) = s
        .strip_prefix("This run: ")
        .and_then(|v| v.strip_suffix('.'))
    {
        return format!("Сейчас: {}.", display_ru(v.to_owned()));
    }
    if let Some(v) = s
        .strip_prefix("Default: ")
        .and_then(|v| v.strip_suffix(". Applies immediately and saves to bindings.ini."))
    {
        return format!(
            "По умолчанию: {}. Действует сразу и сохраняется в bindings.ini.",
            translate(v)
        );
    }
    if let Some(v) = s
        .strip_prefix("Fixed by ")
        .and_then(|v| v.strip_suffix(" in the environment; the file's value is not used."))
    {
        return format!("Задано переменной {v}. Значение из файла не используется.");
    }
    if let Some(v) = s
        .strip_prefix("Takes effect at the next start (")
        .and_then(|v| v.strip_suffix(")."))
    {
        return format!("Нужен перезапуск: {}.", translate(v));
    }
    if let Some(v) = s
        .strip_prefix("HDR10 display peak used by the game is ")
        .and_then(|v| v.strip_suffix(" nits."))
    {
        return format!("Пиковая яркость экрана HDR10 в игре: {v} нит.");
    }
    if s.contains(' ') && let Some(message) = status_text(&s) {
        return message;
    }
    match translate(&s) {
        v if v == s => s,
        v => v.to_owned(),
    }
}

fn translate(s: &str) -> &str {
    match s {
        "Paused while XeSS frame generation uses Intel XeLL." => "Пауза, пока генерация кадров XeSS использует Intel XeLL.",
        "Given to the driver at the title's next frame." => "Настройка передаётся драйверу на следующем кадре.",
        "The driver refused the mode." => "Драйвер отклонил этот режим.",
        "nvngx_latewarp.dll missing (Launcher -> Get Runtimes or copy to dlss/)" => "Нет nvngx_latewarp.dll. Загрузите через лаунчер или скопируйте в dlss/.",
        "NVIDIA Reflex 2 unavailable: NGX feature 15 failed (see log)" => "NVIDIA Reflex 2 недоступен. Ошибка функции NGX 15, см. журнал.",
        "Paused: frame generation is on and LARP_FRAME_WARP_WITH_FG=0" => "Пауза. Включена генерация кадров и LARP_FRAME_WARP_WITH_FG=0.",
        "Paused: FSR/XeSS frame generation (use DLSS or turn it off)" => "Пауза. Отключите генерацию кадров FSR/XeSS или выберите DLSS.",
        "Paused: DLSS-G refused the distortion field (until resize)" => "DLSS-G отклонил поле искажений. Пауза до изменения размера окна.",
        "Paused: picture stretched to the window" => "Пауза. Изображение растянуто до размера окна.",
        "NVIDIA Reflex 2 (calibrating mouse...)" => "NVIDIA Reflex 2 (калибровка мыши...)",
        "NVIDIA Reflex 2 ready (warps while the camera turns)" => "NVIDIA Reflex 2 готов. Коррекция при повороте камеры.",
        "XeSS frame generation is unavailable. Enable it at startup with libxess_fg.dll and libxell.dll installed." => "Для XeSS FG нужны libxess_fg.dll и libxell.dll. Включите при запуске.",
        "Needs the layer's upscaler (DLSS or FSR) on." => "Включите масштабирование DLSS или FSR.",
        "Waits for the title's frame reset." => "Ожидание сброса кадра игрой.",
        "Taken at the next start." => "Применится при следующем запуске.",
        "Series S native mode unavailable. Using Quality." => "Исходное разрешение Series S недоступно. Выбран режим качества.",
        "DLSS answers." => "DLSS отвечает.",
        "XeSS answers." => "XeSS отвечает.",
        "FSR answers." => "FSR отвечает.",
        "Unavailable. See local log for details. Restart to retry." => "Недоступно. Подробности в журнале. Перезапустите для повтора.",
        "Paused for GPU memory. Waiting for 300 stable frames." => "Мало видеопамяти. Ожидание 300 стабильных кадров.",
        "Paused: openNR conflicts with DLSS FG and MFG Unlocker." => "Пауза. Конфликт openNR с DLSS FG и MFG Unlocker.",
        "Enable DLSS, FSR or XeSS upscaling to use Neural Rendering." => "Для нейрорендеринга включите масштабирование DLSS, FSR или XeSS.",
        "Waiting for depth and motion vectors from DLSS, FSR or XeSS." => "Ожидание данных глубины и векторов движения от DLSS, FSR или XeSS.",
        "FSR's own sharpening (RCAS)." => "Встроенная резкость FSR (RCAS).",
        "The title's own upscaler is not sharpened." => "При масштабировании самой игрой резкость не повышается.",
        "Unavailable (NGX SuperSamplingDenoising missing; check bin/dlss/nvngx_dlssd.dll)." => "Нет NGX SuperSamplingDenoising. Проверьте bin/dlss/nvngx_dlssd.dll.",
        "Fell back to DLSS SR after driver refusals." => "Драйвер отклонил запросы. Выполнен возврат к DLSS SR.",
        "Off (DLSS Super Resolution active)." => "Выкл. Активен DLSS Super Resolution.",
        "On (waiting for G-buffer pass)." => "Вкл. Ожидание прохода G-буфера.",
        "not in effect: the title's band choice is not the layer's on this build" => "Не действует. В этой сборке игра выбирает другой диапазон текстур.",
        "Requested, but Windows HDR is off on this display (running SDR)." => "HDR отключён в Windows для этого экрана. Используется SDR.",
        "Crowd density hooks are unavailable for this build." => "В этой сборке плотность пешеходов не регулируется.",
        "Traffic density hooks are unavailable for this build." => "В этой сборке плотность транспорта не регулируется.",
        "Rebind cancelled." => "Переназначение отменено.",
        "not readied" => "не готово",
        "linear HDR" => "линейный HDR",
        "AimSensitivity" => "Чувствительность прицела",
        "Sensitivity" => "Чувствительность стика",
        "InvertY" => "Инверсия оси Y",
        "SprintMode" => "Режим бега",
        "KeyboardDriving" => "Вождение с клавиатуры",
        "VehicleAutoCenter" => "Центровка камеры",
        "NativeActions" => "Команды ПК",
        "WheelWeaponSwitch" => "Смена оружия колесом",
        "AutoPadLayout" => "Автовыбор раскладки",
        "FSR: taken at the title's next present." => "FSR включится со следующего кадра.",

        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn russian_runtime_feedback() {
        for (src, expected) in [
            ("Active: HDR10 (paper white 150 nits).", "HDR10 активен. Яркость белого 150 нит."),
            ("FSR generates 1 to each frame (2x), by 3.1.", "FSR добавляет 1 на кадр (2x), версия 3.1."),
            ("Active at 75% resolution. Pending 100% resolution.", "Активно 75% разрешения. Ожидается 100%."),
            ("Rebind cancelled.", "Переназначение отменено."),
            ("DLSS 2x configured, waiting for samples.", "DLSS 2x настроен. Ждём данные о кадрах."),
            ("NVIDIA Reflex 2 (NGX) | 30 us GPU | input age 1.5 ms | 1.90 deg", "Reflex 2 (NGX) | GPU 30 мкс | ввод 1.5 мс | 1.90 град."),
            ("FSR 3.1 answers.", "FSR 3.1 отвечает."),
            ("NVIDIA Reflex", "NVIDIA Reflex"),
        ] {
            assert_eq!(display_ru(src.to_owned()), expected);
            assert!(expected.chars().count() <= 74);
        }
    }

    #[test]
    fn dlss_generation_status_in_russian() {
        for (src, expected) in [
            ("DLSS 2x configured, waiting for samples.", "DLSS 2x настроен. Ждём данные о кадрах."),
            ("DLSS 3x configured, recent average 2.5x.", "DLSS 3x настроен. В среднем 2.5x."),
            ("DLSS: taken at the title's next present.", "DLSS включится со следующего кадра."),
        ] {
            assert_eq!(dlss_status(src).as_deref(), Some(expected));
            let capped = dlss_status(&format!("{src} 4x requested, cap 2x.")).unwrap();
            assert_eq!(capped, format!("{expected} Запрошено 4x, предел 2x."));
            assert!(capped.chars().count() <= 74);
        }
        assert!(dlss_status("DLSS Ray Reconstruction").is_none());
    }
}
