//! Localize the two F9 layouts after sampling, before rasterization.
use super::super::Panel;

pub(super) fn translate(panel: &mut Panel) {
    for row in &mut panel.rows {
        for span in &mut row.spans {
            let right = span.column + span.text.chars().count() as u16 == panel.columns;
            localize(&mut span.text);
            if right {
                span.column = panel
                    .columns
                    .saturating_sub(span.text.chars().count() as u16);
            }
        }
    }
}

fn localize(text: &mut String) {
    let label = match text.as_str() {
        "fps" => "FPS",
        "Render" => "Рендер",
        "1% low" => "Мин. 1%",
        "0.1% low" => "Мин. 0,1%",
        "longest" => "Макс. кадр",
        "Limiter" => "Лимит",
        "busiest thread" => "Пик нагрузки потока",
        "RAM" => "ОЗУ",
        "DXGI budget" => "Лимит DXGI",
        "shared" => "Общая",
        "pipelines" => "Конвейеры",
        "compiling" => "Сборка",
        "streamed textures" => "Потоковые текстуры",
        "texture objects" => "Объекты текстур",
        "title memory copies" => "Копии памяти игры",
        "fed graphics heap" => "Графическая куча",
        "geometry pieces" => "Геометрия",
        "ray tracing" => "Трассировка лучей",
        "bind scratch, tables" => "Таблицы привязок",
        "frame generation" => "Генерация кадров",
        "sharpening" => "Резкость",
        "ray reconstruction" => "Реконструкция лучей",
        "upload, staging" => "Загрузка и буферы",
        "read-backs" => "Чтение с GPU",
        "diagnostics" => "Диагностика",
        "alias pool, shared" => "Общий пул ресурсов",
        "heaps' free space" => "Свободно в кучах",
        "named by no pool" => "Вне пулов",
        "the smaller ones" => "Остальные пулы",
        "VRAM full" => "VRAM заполнена",
        "off NR or lower Texture detail" => "Отключите NR или снизьте LOD",
        "lower Texture detail or off RR" => "Снизьте LOD или отключите RR",
        "lower Texture detail or DLSS" => "Снизьте LOD текстур или DLSS",
        "close background apps" => "Закройте фоновые программы",
        "clears by itself" => "Дождитесь конца компиляции",
        "no higher cap in F10" => "В F10 уже задан максимум",
        "raise the cap in F10" => "Повысьте лимит в F10",
        "turn off Neural Rendering" => "Отключите нейрорендеринг",
        "enable Frame Gen" | "Frame Gen; graphics won't help" => "Включите генерацию кадров",
        "lower DLSS or resolution" => "Снизьте DLSS или разрешение",
        "input age" => "Задержка",
        "warp gpu" => "Сдвиг GPU",
        "frame warp" => "Frame Warp",
        "no latewarp DLL" => "Нет DLL latewarp",
        "NGX failed" => "Ошибка NGX",
        "off with FG (env)" => "Выкл. с FG (среда)",
        "FG unsupported" => "FG недоступна",
        "field refused" => "Поле отклонено",
        "off: stretched" => "Выкл.: растянуто",
        "calibrating mouse" => "Калибровка мыши",
        "Reflex 2 ready" => "Reflex 2 готов",
        _ => {
            if let Some(n) = text
                .strip_prefix("shaders ")
                .and_then(|v| v.strip_suffix(" left"))
            {
                *text = format!("Шейдеров ещё: {n}");
            } else if let Some((now, queue)) = text
                .strip_suffix(" queued")
                .and_then(|v| v.split_once(" now, "))
            {
                *text = format!("{now}, в очереди {queue}");
            } else if let Some(n) = text.strip_prefix("FPS cap ") {
                *text = format!("{n} FPS");
            } else if text.contains(' ') {
                for (from, to) in [
                    (" MB/frame", " МБ/кадр"),
                    (" GB left", " ГБ своб."),
                    ("shared ", "Общая "),
                    ("RAM ", "ОЗУ "),
                    ("used ", "зан. "),
                    ("  target ", "  цель "),
                    (" PC ", " ПК "),
                    (" busy", " загр."),
                    (" fps", " FPS"),
                    (" ms", " мс"),
                    (" deg", " гр."),
                    (" GB", " ГБ"),
                    (" MB", " МБ"),
                ] {
                    if text.contains(from) {
                        *text = text.replace(from, to);
                    }
                }
            }
            return;
        }
    };
    *text = label.to_owned();
}

#[cfg(test)]
mod tests {
    use super::super::super::{Band, Row, Span, Tone};
    use super::*;

    #[test]
    fn russian_metrics_fit_and_align() {
        for (label, value) in [
            ("1% low", " 56 fps   17.9 ms"),
            ("0.1% low", " 53 fps   18.9 ms"),
            ("longest", " 53 fps   18.9 ms"),
            ("Limiter", "shaders 99999 left"),
            ("Limiter", "shared 999.9 GB left"),
            ("VRAM", "used 10.0  target 10.7 GB"),
            ("compiling", "8 now, 98760 queued"),
            ("texture objects", "9999 MB"),
        ] {
            let mut panel = Panel {
                columns: 30,
                rows: vec![Row {
                    band: Band::Plain,
                    spans: vec![
                        Span {
                            column: 0,
                            text: label.into(),
                            tone: Tone::Dim,
                        },
                        Span {
                            column: 30 - value.len() as u16,
                            text: value.into(),
                            tone: Tone::Value,
                        },
                    ],
                }],
            };
            translate(&mut panel);
            let spans = &panel.rows[0].spans;
            assert!(
                spans[0].text.chars().count() < spans[1].column as usize,
                "{label}"
            );
            assert_eq!(spans[1].column as usize + spans[1].text.chars().count(), 30);
            assert_ne!(spans[1].text, value);
        }
    }
}
