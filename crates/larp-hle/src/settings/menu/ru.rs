//! Russian F10 presentation only. Keep the saved settings and bindings unchanged.
use std::sync::OnceLock;

fn is_ru(tag: &str) -> bool {
    tag.split(['-', '_'])
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("ru"))
}

pub(in crate::settings) fn active() -> bool {
    static RU: OnceLock<bool> = OnceLock::new();
    *RU.get_or_init(|| {
        if let Some(tag) = crate::modules::kernel::game_language_override() {
            return is_ru(tag);
        }
        let mut buf = [0u16; 85];
        let n =
            crate::modules::kernel::GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32);
        n > 0 && is_ru(&String::from_utf16_lossy(&buf[..n as usize - 1]))
    })
}

pub(super) fn tr(s: &str) -> &str {
    if active() { translate(s) } else { s }
}

pub(super) fn display(s: String) -> String {
    if !active() {
        return s;
    }
    for (prefix, label) in [("default (", "авто"), ("title (", "игра")] {
        if let Some(v) = s.strip_prefix(prefix).and_then(|v| v.strip_suffix(')')) {
            return format!("{label} ({})", translate(v));
        }
    }
    if let Some(v) = s.strip_suffix(" deg") {
        return format!("{v} град.");
    }
    if let Some(v) = s.strip_prefix("< ").and_then(|v| v.strip_suffix(" >")) {
        return format!("< {} >", display(v.to_owned()));
    }
    if let Some(v) = s.strip_prefix("File: ") {
        return format!("Файл: {v}");
    }
    if let Some(v) = s
        .strip_prefix("This run: ")
        .and_then(|v| v.strip_suffix('.'))
    {
        return format!("Сейчас: {}.", display(v.to_owned()));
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
    match translate(&s) {
        v if v == s => s,
        v => v.to_owned(),
    }
}

fn translate(s: &str) -> &str {
    match s {
        "the title makes its window and back buffers at this size once, at start" => {
            "игра создаёт окно и буферы кадра только при запуске"
        }
        "the title queries HDR capability once at startup" => {
            "игра проверяет поддержку HDR только при запуске"
        }
        "the title's shaders are translated with it once, at start" => {
            "игра преобразует шейдеры только при запуске"
        }
        "the title's code is patched for it once, before it runs" => {
            "изменения вносятся до запуска игры"
        }
        "a crash was reported after changing reflections during play" => {
            "изменение отражений во время игры может вызвать сбой"
        }
        "Resolution" => "Разрешение",
        "Output size the title renders at: its window, its back buffers and the targets sized from the output (the render size is a part of it)." => {
            "Выходное разрешение игры. Задаёт размер окна, буферов и целей рендеринга, связанных с выходом. Внутреннее разрешение зависит от него."
        }
        "now: borderless fullscreen" => "Сейчас: на весь экран без рамки",
        "now: windowed" => "Сейчас: в окне",
        "dlss" => "DLSS",
        "fsr" => "FSR",
        "xess" => "XeSS",
        "rcas" => "RCAS",
        "cas" => "CAS",
        "Window mode" => "Режим окна",
        "Borderless: fills the whole monitor with Direct Flip and instant Alt+Tab (default). Windowed: standard movable window with a frame. Alt+Enter toggles while playing." => {
            "Без рамки - полноэкранный режим с Direct Flip и мгновенным Alt+Tab. В окне - обычное окно с рамкой. Alt+Enter переключает режим в игре."
        }
        "HDR10 output (BT.2020 PQ). Requires Windows HDR turned on for your display; falls back cleanly to SDR otherwise." => {
            "Вывод HDR10 (BT.2020 PQ). Требуется включить HDR для дисплея в Windows. В остальных случаях используется SDR."
        }
        "HDR peak brightness" => "Пиковая яркость HDR",
        "Brightest highlights in HDR, in nits. Set it to your display's peak brightness. The game's default is 1000." => {
            "Яркость самых светлых участков HDR в нитах. Укажите пиковую яркость экрана. По умолчанию 1000."
        }
        "HDR black level" => "Уровень чёрного HDR",
        "How dark the shadows get in HDR. Lower gives deeper blacks. The game's default is 50." => {
            "Глубина теней в HDR. Чем меньше значение, тем глубже чёрный цвет. По умолчанию 50."
        }
        "HDR brightness" => "Яркость HDR",
        "Overall brightness of the picture in HDR. Highlights stay under the peak brightness. The game's default is 50." => {
            "Общая яркость HDR. Светлые участки не превысят пиковую яркость. По умолчанию 50."
        }
        "HDR HUD brightness" => "Яркость интерфейса в HDR",
        "Brightness of the HUD, the game's menus and the F9 and F10 overlays in HDR, in nits. The default is 150." => {
            "Яркость интерфейса, меню игры и панелей F9 и F10 в HDR, в нитах. По умолчанию 150."
        }
        "Frame-rate cap" => "Ограничение FPS",
        "Frames a second the title aims for: the frame interval it asks for and the least step of its game clock." => {
            "Целевая частота кадров игры. Определяет запрашиваемый интервал между кадрами и минимальный шаг игровых часов."
        }
        "Upscaler" => "Апскейлер",
        "Game Default (TAAU) uses the game's upscaler. At 1920x1080 it renders at 1280x720. Select DLSS, FSR or XeSS to change the render scale." => {
            "В режиме TAAU игра выводит 1920x1080 из 1280x720. Для изменения масштаба рендеринга выберите DLSS, FSR или XeSS."
        }
        "Upscaler mode" => "Режим масштабирования",
        "Series S defaults to Quality (1280x720 at 1920x1080), Series X to Performance. Native DLAA on Series S is experimental up to 2560x1440." => {
            "Series S: качество (1280x720 при 1920x1080). Series X: скорость. На Series S DLAA экспериментален до 2560x1440."
        }
        "Upscaler sharpening" => "Резкость после масштабирования",
        "Sharpening strength for the upscaled picture (off to 1.0): runs AMD RCAS or CAS under DLSS, FSR's own RCAS under FSR, none with the title's own upscaler." => {
            "Резкость после масштабирования (до 1.0). DLSS: AMD RCAS или CAS. FSR: встроенный RCAS. С масштабированием игры не работает."
        }
        "DLSS sharpener" => "Фильтр резкости DLSS",
        "Sharpening filter used with DLSS: AMD RCAS (anti-ringing + denoise, default) or AMD CAS (contrast-adaptive micro-contrast). Switches live." => {
            "Фильтр резкости для DLSS. AMD RCAS подавляет ореолы и шум (по умолчанию), AMD CAS повышает локальный контраст. Переключается в игре."
        }
        "Ray Reconstruction" => "DLSS Ray Reconstruction",
        "Use DLSS to denoise ray-traced reflections and shadows. Requires nvngx_dlssd.dll. The title's spatial filters are configured at startup." => {
            "DLSS убирает шум в отражениях и тенях с трассировкой лучей. Нужен nvngx_dlssd.dll. Фильтры игры задаются при запуске."
        }
        "Neural Rendering (DLSS 5)" => "Нейронный рендеринг (DLSS 5)",
        "Off by default. Native Windows + upscaler. Get Runtimes in System. RTX 50 uses NVIDIA-signed NGX. RTX 20/30/40 uses hash-pinned openNR." => {
            "По умолчанию выкл. Нужны Windows и масштабирование. Компоненты в меню Система. RTX 50: NGX от NVIDIA. RTX 20/30/40: openNR с проверкой хеша."
        }
        "Neural Rendering resolution" => "Разрешение нейрорендеринга",
        "Sets the model resolution. Lower settings reduce GPU work and fine detail. The display resolution stays the same." => {
            "Разрешение модели. При снижении уменьшаются нагрузка на GPU и детализация. Разрешение экрана не меняется."
        }
        "Frame generation" => "Генерация кадров",
        "Pictures generated between the title's frames: one, two or three to each (2x to 4x; FSR is 2x; XeSS is 2x on NVIDIA/AMD and up to 4x on Intel Arc). Needs DLSS, FSR or XeSS upscaling." => {
            "Число кадров между кадрами игры. Нужны DLSS (2x-4x), FSR (2x) или XeSS (2x на NVIDIA/AMD, до 4x на Intel Arc)."
        }
        "Frame generator" => "Генератор кадров",
        "What generates the pictures between the title's frames: NVIDIA DLSS frame generation (Streamline; RTX 40/50 or MFG-Unlocker), AMD FSR (2x on any card), or Intel XeSS (2x on NVIDIA/AMD, 2x-4x on Intel Arc; libxess_fg.dll + libxell.dll in xess\\ beside vodka.exe; takes effect on restart)." => {
            "Генерация кадров: DLSS (RTX 40/50 или MFG-Unlocker), FSR (2x) или XeSS (2x, на Arc до 4x). Для XeSS нужен перезапуск."
        }
        "The driver starts each frame's game tick as late as the card can take the frame, so what the pad does shows sooner. Boost also holds the card at its highest clock. NVIDIA cards." => {
            "Снижает задержку ввода на NVIDIA, откладывая расчёт кадра до готовности GPU. Boost также удерживает максимальную частоту."
        }
        "Experimental. Warps the 3D view to your aim. RTX, nvngx_latewarp.dll and an upscaler. Alone or with DLSS FG, not FSR/XeSS FG. Off by default." => {
            "Подстраивает вид под прицел. Нужны RTX, nvngx_latewarp.dll и масштабирование. Совместимо с DLSS FG, но не с FSR/XeSS FG. Эксперимент."
        }
        "Frame Warp reach" => "Угол поворота Frame Warp",
        "Degrees Frame Warp may turn a frame (less in 3rd person, vehicles, low FPS). Above 1.9 leaves NGX's cleanest kernel: more edge smear." => {
            "Угол поворота кадра в градусах. Меньше от третьего лица, в машине и при низком FPS. Выше 1.9 сильнее размытие по краям."
        }
        "Texture detail" => "Детализация текстур",
        "Streamed textures one or two levels coarser than the title asks for, at every distance: each level down takes about three quarters off the nearest textures' memory on the card. For a card whose memory fills (the VRAM row of the panel, F9)." => {
            "Снижает детализацию текстур на 1-2 уровня. Каждый шаг экономит около 75% памяти ближайших текстур. Расход памяти см. на панели F9."
        }
        "Depth of field" => "Глубина резкости",
        "Experimental. Off: no depth-of-field blur, everything stays in focus." => {
            "Экспериментально. При выключении глубины резкости всё изображение остаётся в фокусе."
        }
        "First-person view" => "Вид от первого лица",
        "Switches to the character's view on foot and while driving. F7 also toggles it. Game build 1.0.2.1 only." => {
            "Включает вид от первого лица пешком и в транспорте. Переключается также по F7. Только для версии игры 1.0.2.1."
        }
        "First-person FOV" => "Угол обзора",
        "Base horizontal field of view at 16:9. Zoom still works." => {
            "Базовый угол обзора по горизонтали для 16:9. Приближение по-прежнему работает."
        }
        "Vignette" => "Виньетка",
        "Experimental. Off: the corners of the picture are not darkened (the final pass runs a little slower)." => {
            "Экспериментально. При выключении углы кадра остаются светлыми, а финальный проход немного замедляется."
        }
        "Aim and speed vignette" => "Виньетка: прицел и скорость",
        "Experimental, game build 1.0.2.1 only. Off: no dark vignette when aiming or moving fast; the exposure then stays as it is too." => {
            "Только версия 1.0.2.1. При отключении во время прицеливания и на скорости края не темнеют и экспозиция не меняется. Эксперимент."
        }
        "Dark screen edges" => "Тёмные края экрана",
        "Experimental, partial: if square blocks show, turn it back on. Off: the top, bottom and sides are not darkened." => {
            "Экспериментально (частично). При выключении края экрана остаются светлыми. Включите снова при появлении квадратных артефактов."
        }
        "Heat haze" => "Марево",
        "Experimental. Off: skips heat shimmer distortion while keeping sky and atmosphere intact." => {
            "Экспериментально. При выключении пропускается эффект дрожания воздуха, небо и атмосфера сохраняются."
        }
        "Draw distance scale" => "Дальность прорисовки",
        "Scales object and grass detail distances and raises small-object culling below 100% to cut CPU draw calls live." => {
            "Дальность детализации объектов и травы. Ниже 100% скрывает больше мелких объектов, снижая нагрузку на процессор."
        }
        "Crowd density" => "Плотность пешеходов",
        "Scales ambient pedestrian and scenario spawn density live (0% to 150%) to cut CPU AI and draw load (1.0.2.1)." => {
            "Плотность пешеходов и уличных событий (0-150%). Снижение разгружает процессор. Действует сразу в версии 1.0.2.1."
        }
        "Traffic density" => "Плотность транспорта",
        "Scales road and parked vehicle spawn density live (0% to 150%) to cut CPU simulation and draw load (1.0.2.1)." => {
            "Плотность движущихся и припаркованных машин (0-150%). Снижение разгружает процессор. Действует сразу в версии 1.0.2.1."
        }
        "Render scale (title's)" => "Масштаб рендеринга игры",
        "The title's own render size as a part of the output size; while DLSS or FSR upscales its size is used instead." => {
            "Внутреннее разрешение игры как доля выходного. При включении DLSS или FSR используется разрешение выбранного режима."
        }
        "Temporal anti-aliasing" => "Временное сглаживание",
        "The title's temporal anti-aliasing: 0 turns it off, above 0 on (1 is the title's default)." => {
            "Временное сглаживание игры. 0 отключает эффект, любое значение выше 0 включает его. По умолчанию - 1."
        }
        "Motion blur" => "Размытие в движении",
        "The title's motion blur." => "Размытие в движении, применяемое игрой.",
        "Motion blur limit" => "Предел размытия в движении",
        "Longest blur, the limit of the motion blur's length (the title's default is 16)." => {
            "Максимальная длина размытия в движении. Значение игры по умолчанию - 16."
        }
        "Motion blur scale" => "Масштаб размытия в движении",
        "Strength of the motion blur, a factor on its length (the title's default is 1)." => {
            "Множитель длины размытия в движении. Значение игры по умолчанию - 1."
        }
        "Gamma" => "Гамма",
        "The picture's gamma, 2.4 at the title's default of 15 (gamma x 0.0533 + 1.6)." => {
            "Гамма изображения. При значении 15 по умолчанию она равна 2,4 (параметр x 0,0533 + 1,6)."
        }
        "Sync interval" => "Интервал синхронизации",
        "Display refreshes a frame; it sets the frame rate only while the frame-rate cap is 0." => {
            "Интервал обновления кадра на дисплее. Определяет частоту кадров, если ограничение равно 0."
        }
        "Rain Fix override (F10)" => "Настройка дождя в F10",
        "Default follows the launcher. On or Off overrides it immediately. Missions and cutscenes keep their own rain." => {
            "По умолчанию берётся настройка лаунчера. Вкл. и Выкл. действуют сразу. В заданиях и роликах дождём управляет игра."
        }
        "Performance overlay size" => "Размер панели F9",
        "Resize the F9 performance overlay and its text. Large sizes shrink to fit the screen." => {
            "Размер панели F9 и текста. Если панель не помещается на экране, она автоматически уменьшается."
        }
        "Perf Alerts" => "Уведомления о FPS",
        "Auto warns only when VRAM, memory or shader compiling hurts FPS (F11 hides it). Always shows what limits FPS at the top. Off: none." => {
            "Авто: предупреждать при падении FPS из-за памяти или компиляции шейдеров (F11 скрывает). Всегда: причина вверху. Выкл.: скрыть всё."
        }
        "Desired frame rate" => "Целевая частота кадров",
        "A frame rate the title keeps beside the cap; no reader of it was found." => {
            "Частота кадров, которую игра хранит отдельно от ограничения. Использование параметра не обнаружено."
        }
        "Sun shadow quality" => "Качество теней от солнца",
        "Quality of the sun's shadows." => "Качество теней от солнца.",
        "Global illumination quality" => "Качество глобального освещения",
        "Quality of the global illumination." => "Качество глобального освещения.",
        "Graphics quality preset" => "Профиль качества графики",
        "The title's graphics preset number; no reader of it was found." => {
            "Номер графического профиля игры. Использование параметра не обнаружено."
        }
        "Lighting quality" => "Качество освещения",
        "Quality of the lighting." => "Качество освещения.",
        "Local shadow quality" => "Качество локальных теней",
        "Quality of the shadows of local lights." => {
            "Качество теней от локальных источников света."
        }
        "Mirror quality" => "Качество зеркал",
        "Quality of mirror reflections." => "Качество зеркальных отражений.",
        "Particle quality" => "Качество частиц",
        "Quality of particles." => "Качество частиц.",
        "Reflection quality" => "Качество отражений",
        "Quality of reflections." => "Качество отражений.",
        "Subsurface scattering" => "Подповерхностное рассеивание",
        "Quality of subsurface scattering (skin and the like)." => {
            "Качество подповерхностного рассеяния (кожа и тому подобное)."
        }
        "Tessellation" => "Тесселяция",
        "Tessellation level." => "Уровень тесселяции.",
        "Texture quality" => "Качество текстур",
        "Texture quality; no reader of it was found." => {
            "Качество текстур. Использование параметра не обнаружено."
        }
        "Volumetrics quality" => "Качество объёмных эффектов",
        "Quality of volumetric effects (fog, light shafts)." => {
            "Качество объёмных эффектов (туман, лучи света)."
        }
        "Water quality" => "Качество воды",
        "Quality of water." => "Качество воды.",
        "Asynchronous compute" => "Асинхронные вычисления",
        "Lets the title run work on its asynchronous compute queue." => {
            "Разрешает игре использовать очередь асинхронных вычислений."
        }
        "Light through thin surfaces" => "Свет сквозь тонкие поверхности",
        "Quality of light through thin surfaces (leaves, cloth)." => {
            "Качество проходящего через тонкие поверхности света (листья, ткань)."
        }
        "Ray-tracing structure quality" => "Качество структур трассировки",
        "Quality of the ray-tracing structures." => "Качество структур трассировки лучей.",
        "Damage models" => "Модели повреждений",
        "Damage models of vehicles and objects." => "Модели повреждений транспорта и объектов.",
        "Decal quality" => "Качество декалей",
        "Quality of decals." => "Качество декалей.",
        "Decoration texture shift" => "Смещение текстур декора",
        "Resolution of decoration textures, as a power-of-two shift down." => {
            "Делит разрешение текстур декора на степень двойки."
        }
        "Deep surface quality" => "Качество глубоких поверхностей",
        "Quality of deep surfaces (snow, mud, sand that deforms)." => {
            "Качество деформируемых поверхностей (снег, грязь, песок)."
        }
        "Sun screen-space shadows" => "Экранные тени от солнца",
        "Quality of the sun's screen-space shadows." => {
            "Качество теней от солнца в экранном пространстве."
        }
        "Fur display quality" => "Качество отображения меха",
        "Quality of fur." => "Качество меха.",
        "Grass detail distance" => "Дальность детализации травы",
        "Distance scale of grass detail." => "Множитель расстояния для уровней детализации травы.",
        "Hair memory budget" => "Память для волос",
        "Memory budget of hair on the card." => "Лимит видеопамяти для волос.",
        "Hair simulation quality" => "Качество симуляции волос",
        "Quality of the hair simulation." => "Качество симуляции волос.",
        "Object detail distance" => "Дальность детализации объектов",
        "Distance scale of object detail." => {
            "Множитель расстояния для уровней детализации объектов."
        }
        "Texture distance, all" => "Дальность текстур, все",
        "Texture detail distance scale, all textures." => {
            "Множитель расстояния смены детализации для всех текстур."
        }
        "Texture distance, high mat." => "Текстуры: выс. качество",
        "Texture detail distance scale, high-detail materials." => {
            "Множитель расстояния смены детализации текстур высокодетализированных материалов."
        }
        "Texture distance, medium mat." => "Текстуры: сред. качество",
        "Texture detail distance scale, medium-detail materials." => {
            "Множитель расстояния смены детализации текстур материалов средней детализации."
        }
        "Texture distance, low mat." => "Текстуры: низ. качество",
        "Texture detail distance scale, low-detail materials." => {
            "Множитель расстояния смены детализации текстур материалов низкой детализации."
        }
        "Texture distance, buildings" => "Дальность текстур, здания",
        "Texture detail distance scale, buildings." => {
            "Множитель расстояния смены детализации текстур зданий."
        }
        "Texture distance, objects" => "Дальность текстур, объекты",
        "Texture detail distance scale, objects." => {
            "Множитель расстояния смены детализации текстур объектов."
        }
        "Texture distance, HD models" => "Дальность текстур, HD-модели",
        "Texture detail distance scale, high-detail models." => {
            "Множитель расстояния смены детализации текстур высокодетализированных моделей."
        }
        "Texture distance, lone HD" => "Текстуры: отдельные HD",
        "Texture detail distance scale, high-detail models without a parent." => {
            "Множитель расстояния смены детализации текстур высокодетализированных моделей без родительского объекта."
        }
        "Texture distance, distant" => "Текстуры: дальние",
        "Texture detail distance scale, distant models." => {
            "Множитель расстояния смены детализации текстур удалённых моделей."
        }
        "Texture distance, far 1" => "Текстуры: дальность 1",
        "Texture detail distance scale, far models, level 1." => {
            "Множитель расстояния смены детализации текстур дальних моделей, уровень 1."
        }
        "Texture distance, far 2" => "Текстуры: дальность 2",
        "Texture detail distance scale, far models, level 2." => {
            "Множитель расстояния смены детализации текстур дальних моделей, уровень 2."
        }
        "Texture distance, far 3" => "Текстуры: дальность 3",
        "Texture detail distance scale, far models, level 3." => {
            "Множитель расстояния смены детализации текстур дальних моделей, уровень 3."
        }
        "Texture distance, far 4" => "Текстуры: дальность 4",
        "Texture detail distance scale, far models, level 4." => {
            "Множитель расстояния смены детализации текстур дальних моделей, уровень 4."
        }
        "Small object cull size" => "Отсечение мелких объектов",
        "Size under which small objects are not drawn." => {
            "Минимальный размер отображаемых объектов."
        }
        "Texture upgrades a frame" => "Улучшений текстур за кадр",
        "Texture detail upgrades the streamer makes a frame at most." => {
            "Максимальное число повышений детализации текстур за кадр."
        }
        "Texture streaming quality" => "Потоковая загрузка текстур",
        "Quality of texture streaming." => "Качество потоковой загрузки текстур.",
        "Lens flare resolution shift" => "Разрешение бликов объектива",
        "Resolution of lens flares, as a power-of-two division of the screen." => {
            "Делит экранное разрешение бликов объектива на степень двойки."
        }
        "People texture limit" => "Лимит текстур персонажей",
        "Highest texture quality of people." => "Максимальное качество текстур персонажей.",
        "People props texture limit" => "Лимит текстур аксессуаров",
        "Highest texture quality of people's props." => {
            "Максимальное качество текстур предметов персонажей."
        }
        "Parallax occlusion quality" => "Качество параллакс-окклюзии",
        "Quality of parallax occlusion mapping." => {
            "Качество параллаксного отображения с окклюзией."
        }
        "Ray-traced sun shadows" => "Тени от солнца (RT)",
        "Ray-traced shadows of the sun." => "Тени от солнца, рассчитанные трассировкой лучей.",
        "Ray-traced local shadows" => "Локальные тени (RT)",
        "Ray-traced shadows of local lights." => {
            "Тени от локальных источников, рассчитанные трассировкой лучей."
        }
        "Ray-traced distant lights" => "Дальние источники света (RT)",
        "Ray-traced shadows of distant lights." => {
            "Тени от дальних источников, рассчитанные трассировкой лучей."
        }
        "Ray-traced moving shadows" => "Движущиеся тени (RT)",
        "Ray-traced shadows of moving objects." => {
            "Тени от движущихся объектов, рассчитанные трассировкой лучей."
        }
        "See-through shadow quality" => "Качество полупрозрачных теней",
        "Quality of shadows of see-through surfaces." => "Качество теней прозрачных поверхностей.",
        "Tinted see-through shadows" => "Цветные полупрозрачные тени",
        "Tinted shadows of see-through surfaces." => "Окрашенные тени от прозрачных поверхностей.",
        "Grass shadows" => "Тени от травы",
        "Quality of grass shadows." => "Качество теней травы.",
        "Long shadows" => "Длинные тени",
        "Long shadows." => "Длинные тени.",
        "Particle shadows" => "Тени от частиц",
        "Shadows of particles." => "Тени частиц.",
        "Soft shadows" => "Мягкие тени",
        "Soft shadows." => "Мягкие тени.",
        "Sharpening strength (adv.)" => "Сила повышения резкости (доп.)",
        "A second sharpening strength, of the advanced part; no reader of it was found." => {
            "Дополнительная интенсивность повышения резкости. Использование параметра не обнаружено."
        }
        "Screen-space samples" => "Экранные выборки",
        "Samples of the screen-space reflection and occlusion." => {
            "Число выборок для отражений и окклюзии в экранном пространстве."
        }
        "Transfer queues" => "Очереди передачи данных",
        "Lets the title use its transfer queues." => {
            "Разрешает игре использовать очереди передачи данных."
        }
        "Tree quality" => "Качество деревьев",
        "Quality of trees." => "Качество деревьев.",
        "Tree tessellation" => "Тесселяция деревьев",
        "Tessellation of trees." => "Тесселяция деревьев.",
        "Imposter quality" => "Качество импосторов",
        "Quality of imposters (flat stand-ins for distant objects)." => {
            "Качество плоских заменителей дальних объектов."
        }
        "Vehicle detail bias" => "Детализация транспорта",
        "Detail bias of vehicles." => "Смещение детализации транспорта.",
        "Vehicle texture limit" => "Лимит текстур транспорта",
        "Highest texture quality of vehicles." => "Максимальное качество текстур транспорта.",
        "High-detail vehicles" => "Высокая детализация машин",
        "Vehicles in high detail at once." => {
            "Число одновременно отображаемых высокодетализированных машин."
        }
        "Volumetric lighting quality" => "Качество объёмного освещения",
        "Quality of the lighting of volumetric effects." => "Качество освещения объемных эффектов.",
        "Volumetric full resolution" => "Объёмные эффекты: полное разр.",
        "Ray marching of volumetric effects at an unclamped resolution." => {
            "Маршировка лучей для объёмных эффектов без ограничения разрешения."
        }
        "Water lighting quality" => "Качество освещения воды",
        "Quality of the lighting of water." => "Качество освещения воды.",
        "Water reflection width" => "Ширина отражений на воде",
        "Width of the water reflection." => "Ширина отражения воды.",
        "Water reflection height" => "Высота отражений на воде",
        "Height of the water reflection." => "Высота отражения воды.",
        "Water screen-space reflection" => "Экранные отражения на воде",
        "Screen-space reflections on water." => "Отражения на воде в экранном пространстве.",
        "Water simulation quality" => "Качество симуляции воды",
        "Quality of the water simulation." => "Качество моделирования воды.",
        "Water wave simulation" => "Симуляция волн",
        "Quality of the water surface wave simulation." => {
            "Качество моделирования поверхностных волн воды."
        }
        "Water tessellation" => "Тесселяция воды",
        "Tessellation of water." => "Тесселяция воды.",
        "Weapon texture limit" => "Лимит текстур оружия",
        "Highest texture quality of weapons." => "Максимальное качество текстур оружия.",
        "Height-map shadow quality" => "Качество теней по карте высот",
        "Quality of the world height-map shadows." => "Качество теней по карте высот мира.",
        "Map multisampling" => "Мультисэмплинг карты",
        "Multisampling of the map." => "Мультисэмплинг карты.",
        "Variable-rate shading" => "Шейдинг с переменной частотой",
        "Variable-rate shading." => "Затенение с переменной частотой (VRS).",
        "Time-of-day quality" => "Качество смены времени суток",
        "Quality of the time-of-day effects." => "Качество эффектов времени суток.",
        "Texture level bias" => "Смещение уровня текстур",
        "Texture level bias added by hand (below 0 sharper, above 0 blurrier)." => {
            "Ручное смещение уровня детализации текстур. Значения ниже 0 повышают резкость, выше 0 - размывают."
        }
        "Move / Gas (LS Up)" => "Вперёд / газ (LS вверх)",
        "Move forward on foot, accelerate in vehicles when KeyboardDriving=1." => {
            "Идти вперёд. В транспорте при KeyboardDriving=1 - газ."
        }
        "Back / Brake (LS Down)" => "Назад / тормоз (LS вниз)",
        "Move backward on foot, brake/reverse in vehicles when KeyboardDriving=1." => {
            "Идти назад. В транспорте при KeyboardDriving=1 - тормоз или задний ход."
        }
        "Strafe / Steer Left" => "Шаг / поворот влево",
        "Left stick left." => "Левый стик влево.",
        "Strafe / Steer Right" => "Шаг / поворот вправо",
        "Left stick right." => "Левый стик вправо.",
        "Auto-Sprint (Optional)" => "Автобег",
        "Optional dedicated sprint key while moving (uses SprintMode: tap/holda/click/hold). Default none since A = Shift, Enter." => {
            "Отдельная клавиша бега в движении (SprintMode: tap/holda/click/hold). По умолчанию не задана: A назначена на Shift и Enter."
        }
        "Shoot / Right Trigger" => "Стрельба / правый курок",
        "Hold O for half RT. Add Alt (RightStickMouse) outside paired prompts or in vehicles. Top-row 9/0 lower/raise. Release O to reset. Free keys only." => {
            "O - половина RT. В машине или вне парных подсказок добавьте Alt. 9/0 сверху: слабее/сильнее. Отпустите O для сброса. Только свободные клавиши."
        }
        "Aim / Left Trigger" => "Прицел / левый курок",
        "Hold U for half LT. Add Alt (RightStickMouse) outside paired prompts or in vehicles. Top-row 7/8 lower/raise. Release U to reset. Free keys only." => {
            "U - половина LT. В машине или вне парных подсказок добавьте Alt. 7/8 сверху: слабее/сильнее. Отпустите U для сброса. Только свободные клавиши."
        }
        "Sprint / Confirm (A)" => "Бег / подтверждение (A)",
        "Xbox A button: sprint/run, swim faster, confirm in menus (Shift + Enter by default)." => {
            "Кнопка A на Xbox: бег, быстрое плавание и подтверждение в меню. По умолчанию Shift и Enter."
        }
        "Reload / Cancel (B)" => "Перезарядка / отмена (B)",
        "Xbox B button (reload, cancel/back)." => {
            "Кнопка B на Xbox: перезарядка, отмена или возврат."
        }
        "Jump / Melee (X)" => "Прыжок / ближний бой (X)",
        "Xbox X button (jump, climb, boat jump, Auto Drive, Camera 1/2/3 on Hold Down, drive-by weapon switch)." => {
            "Кнопка X на Xbox: прыжок, лазание, прыжок на лодке, ближний бой."
        }
        "Enter / Exit Vehicle (Y)" => "Сесть / выйти (Y)",
        "Xbox Y button." => "Кнопка Y на Xbox.",
        "Weapon Wheel / Loadout (LB)" => "Колесо оружия / набор (LB)",
        "Xbox Left Bumper." => "Левый бампер Xbox.",
        "Cover / Car Fire (RB)" => "Укрытие / огонь из машины (RB)",
        "Xbox Right Bumper." => "Правый бампер Xbox.",
        "Crouch / Gear (LS)" => "Присесть / шасси (LS)",
        "Crouch on foot. Driving uses Shift/Ctrl to lean. In flight dedicated pitch keys take priority." => {
            "Пешком - присесть. За рулём Shift/Ctrl отвечают за наклон. В полёте приоритет у отдельных клавиш тангажа."
        }
        "Look Behind (RS)" => "Оглянуться (RS)",
        "Xbox Right Stick click." => "Нажатие правого стика Xbox.",
        "Focus / Special (LS+RS)" => "Фокус / способность (LS+RS)",
        "1-button LS + RS press simultaneously." => "Одновременное нажатие LS и RS одной клавишей.",
        "Pause / Menu (Start)" => "Пауза / меню (Start)",
        "Open pause menu." => "Открыть меню паузы.",
        "View (Controller)" => "View (геймпад)",
        "Sends the View button using the active controller layout. For Quick Navigation, hold D-Pad Down and press Space to cycle cameras. Press F7 for first-person view." => {
            "Кнопка View в текущей раскладке. Для быстрой навигации удерживайте крестовину вниз. Пробел меняет камеру. F7 - вид от первого лица."
        }
        "Map / View" => "Карта / View",
        "Sends the View button to open the map. For Quick Navigation, hold D-Pad Down and press Space to cycle cameras. Press F7 for first-person view." => {
            "View открывает карту. Удерживайте крестовину вниз для навигации и нажимайте пробел для смены камеры. F7 - вид от первого лица."
        }
        "D-Pad Up (Phone)" => "Крестовина вверх (телефон)",
        "D-Pad Up / Cellphone." => "Крестовина вверх: телефон.",
        "D-Pad Down" => "Крестовина вниз",
        "Hold for Quick Navigation. Press Space while holding to cycle cameras." => {
            "Удерживайте для быстрой навигации. Нажмите пробел, не отпуская клавишу, чтобы сменить камеру."
        }
        "D-Pad Left" => "Крестовина влево",
        "D-Pad Left / Vehicle Menu." => "Крестовина влево: меню транспорта.",
        "D-Pad Right / Interact" => "Крестовина вправо / действие",
        "D-Pad Right / Context Interact / Partner Menu." => {
            "Крестовина вправо: взаимодействие или меню напарника."
        }
        "Horn" => "Сигнал",
        "Sound the horn while driving. Ctrl and Shift are reserved for leaning by default." => {
            "Подать сигнал за рулём. Ctrl и Shift по умолчанию отвечают за наклон."
        }
        "Driving Handbrake (A)" => "Ручной тормоз (A)",
        "Land-vehicle handbrake when KeyboardDriving=1 (boats keep Space=X to jump)." => {
            "Ручной тормоз при KeyboardDriving=1. На лодке пробел (X) по-прежнему отвечает за прыжок."
        }
        "Aircraft Yaw Left (X)" => "Рыскание влево (X)",
        "Yaw left in aircraft when KeyboardDriving=1 (Space fires RB when Q is yaw)." => {
            "При KeyboardDriving=1 поворот влево в полёте. Если назначена Q, пробел отвечает за огонь (RB)."
        }
        "Aircraft Yaw Right (B)" => "Рыскание вправо (B)",
        "Yaw right in aircraft when KeyboardDriving=1 (default E; Delete disables)." => {
            "При KeyboardDriving=1 поворот вправо в полёте. По умолчанию E. Delete снимает назначение."
        }
        "Aircraft Pitch Forward" => "Опустить нос",
        "Lower the nose. Bind both pitch directions to use forward/back for throttle." => {
            "Опустить нос. Назначьте оба направления тангажа, чтобы управлять тягой клавишами вперёд и назад."
        }
        "Aircraft Pitch Back" => "Поднять нос",
        "Raise the nose. Clear either pitch direction to restore forward/back for pitch." => {
            "Поднять нос. Снимите одно из назначений тангажа, чтобы вернуть управление клавишами вперёд и назад."
        }
        "Aircraft Landing Gear (LS)" => "Шасси (LS)",
        "Toggle landing gear while piloting. This key takes priority over Quick Throw." => {
            "Выпустить или убрать шасси. Имеет приоритет над быстрым броском."
        }
        "Vehicle Headlights (Native)" => "Фары",
        "Native PC headlights toggle in cars without ducking (requires NativeActions=1)." => {
            "Переключить фары, не пригибаясь (NativeActions=1)."
        }
        "Quick Throw / Detonate" => "Быстрый бросок / подрыв",
        "Native PC quick-throw while aiming and detonate explosives (requires NativeActions=1)." => {
            "Быстрый бросок при прицеливании или подрыв взрывчатки (NativeActions=1)."
        }
        "Switch Shoulder (Aiming)" => "Смена плеча при прицеливании",
        "Native PC camera shoulder swap while aiming on foot without jumping (requires NativeActions=1)." => {
            "Сменить плечо камеры при прицеливании пешком без прыжка (NativeActions=1)."
        }
        "Swim Dive (Native)" => "Нырнуть",
        "Native PC underwater dive key while swimming (requires NativeActions=1)." => {
            "Нырнуть во время плавания (NativeActions=1)."
        }
        "Vehicle Drive-By Aim" => "Прицел из транспорта",
        "Native PC car/boat drive-by aim without braking or opening Weapon Wheel (requires NativeActions=1)." => {
            "Целиться из машины или лодки без торможения и открытия колеса оружия (NativeActions=1)."
        }
        "Mouse -> Right Stick" => "Мышь как правый стик",
        "Hold under NativeAim=1 for a steady 360-degree Right Stick with mouse (hotwiring/lockpicking/fishing)." => {
            "При NativeAim=1 удерживайте для вращения правого стика мышью на 360 градусов при взломе или рыбалке."
        }
        "Right Stick Up (Minigame)" => "Правый стик вверх (мини-игра)",
        "Keyboard Right Stick up fallback. Hold the mouse right-stick modifier (default Alt) for full WASD in vehicles." => {
            "Правый стик вверх с клавиатуры. В транспорте удерживайте модификатор стика (обычно Alt) для всех направлений WASD."
        }
        "Right Stick Down (Minigame)" => "Правый стик вниз (мини-игра)",
        "Keyboard Right Stick down fallback (hotwiring/lockpicking)." => {
            "Правый стик вниз с клавиатуры при взломе."
        }
        "Right Stick Left (Minigame)" => "Правый стик влево (мини-игра)",
        "Keyboard Right Stick left fallback (hotwiring/lockpicking)." => {
            "Правый стик влево с клавиатуры при взломе."
        }
        "Right Stick Right (Minigame)" => "Правый стик вправо (мини-игра)",
        "Keyboard Right Stick right fallback (hotwiring/lockpicking)." => {
            "Правый стик вправо с клавиатуры при взломе."
        }
        "Aim sensitivity" => "Чувствительность прицела",
        "1:1 native mouse sensitivity (rad/count). Hotkeys: [ / ] adjust live." => {
            "Чувствительность мыши 1:1 (радиан на отсчёт). Меняется клавишами [ и ]."
        }
        "Stick sensitivity" => "Чувствительность стика",
        "Mouse-to-right-stick speed (used on weapon wheel and Alt RightStickMouse)." => {
            "Скорость эмуляции правого стика мышью в колесе оружия и при удержании Alt (RightStickMouse)."
        }
        "Invert Y" => "Инверсия оси Y",
        "Invert vertical 1:1 mouse aiming." => {
            "Инвертировать движение мыши по вертикали при прицеливании 1:1."
        }
        "Sprint mode" => "Режим бега",
        "Optional Auto-Sprint mode: tap (auto-tap A), holda (hold A), click/hold (LS for Standard FPS)." => {
            "Автобег: tap - повторные нажатия A, holda - удержание A, click/hold - нажатие или удержание LS в режиме Standard FPS."
        }
        "Keyboard driving" => "Вождение с клавиатуры",
        "W/S gas/brake or throttle, Shift/Ctrl lean or pitch, Space handbrake/boat jump, Q/E yaw, G gear. F5 toggles." => {
            "W/S - газ и тормоз или тяга, Shift/Ctrl - наклон или тангаж, пробел - ручник или прыжок лодки, Q/E - рыскание, G - шасси. F5 - вкл./выкл."
        }
        "Vehicle auto-center" => "Центровка камеры за машиной",
        "Vehicle follow camera: auto (1.5s mouse hold), off (never), or on (stock). F8 cycles live." => {
            "Авто - задержка 1,5 с после движения мыши. Выкл. - без центровки. Вкл. - как в игре. F8 меняет режим."
        }
        "Native PC actions" => "Команды ПК",
        "Direct PC native controls: wheel weapon switch, H headlights, G quick-throw, X shoulder, Ctrl dive, RMB car aim." => {
            "Колесо мыши - смена оружия, H - фары, G - быстрый бросок, X - смена плеча, Ctrl - нырнуть, ПКМ - прицел из машины."
        }
        "Wheel weapon switch" => "Смена оружия колесом мыши",
        "Scroll wheel cycles weapons on foot and items inside Weapon Wheel (Map zoom and Menus unaffected)." => {
            "Прокрутка меняет оружие при ходьбе и предметы в колесе оружия. На масштаб карты и меню не влияет."
        }
        "Automatic controller layout" => "Автовыбор раскладки геймпада",
        "Adapt on-foot keys to the controller layout. Turn off to send the buttons you mapped." => {
            "Подстраивать клавиши пешего управления под раскладку геймпада. Отключите для использования своих назначений."
        }
        "Button prompts" => "Значки кнопок",
        "On-screen icon style: auto (PC key caps with bindings.ini), keys, xbox, or playstation." => {
            "Авто - клавиши ПК при наличии bindings.ini. Также можно выбрать клавиши, Xbox или PlayStation."
        }
        "Reset controls to defaults" => "Сбросить управление",
        "press Enter" => "Нажмите Enter",
        "Restore all default Mouse & Keyboard settings and bindings in bindings.ini." => {
            "Восстановить стандартные настройки мыши и клавиатуры и назначения клавиш в bindings.ini."
        }
        "Settings" => "Настройки",
        "Picture" => "Изображение",
        "HDR & FX" => "HDR и эффекты",
        "Untested" => "Не проверено",
        "Controls" => "Управление",
        "now" => "сразу",
        "now, resets" => "со сбросом",
        "next start" => "при запуске",
        "rebind" => "назначить",
        "listening" => "ожидание",
        "[ Press key... ]" => "[ Нажмите клавишу ]",
        "[Reset]" => "[Сброс]",
        "Limiter:" => "Лимит:",
        "measuring..." => "замер...",
        "environment" => "перем. среды",
        "Display, performance, upscaling, and world density." => {
            "Экран, масштабирование, пешеходы и транспорт."
        }
        "HDR, camera, screen effects, and overlay options." => {
            "HDR, камера, эффекты и параметры панелей."
        }
        "Read by the title; their effect on this host is not known." => {
            "Игра читает эти настройки. Их влияние на этом ПК неизвестно."
        }
        "Live Mouse & Keyboard (set in-game Controls preset to Classic)." => {
            "Мышь и клавиатура. В игре выберите классическое управление."
        }
        "Press any keyboard key or Mouse1..Mouse5 to bind. Esc cancels; Delete clears." => {
            "Нажмите клавишу или кнопку мыши 1-5. Esc - отменить, Delete - убрать назначение."
        }
        "Applies immediately and saves to bindings.ini. Hotkeys: F5 on-foot, F6 cursor, F8 auto-center, [/] sens." => {
            "Действует сразу и сохраняется в bindings.ini. F5 - пешком, F6 - курсор, F8 - центровка, [ и ] - чувствительность."
        }
        "Inactive: Mouse & Keyboard disabled (LARP_MNK=0, Enabled=0, or invalid bindings.ini)." => {
            "Мышь отключена: LARP_MNK=0, Enabled=0 или ошибка в bindings.ini."
        }
        "Press key or Mouse1-5   Esc cancel   Delete clear" => {
            "Клавиша или кнопка мыши 1-5   Esc отмена   Delete очистить"
        }
        "Left/Right choose   A/Enter set   B/Esc cancel" => {
            "Влево/вправо выбор   A/Enter применить   B/Esc отмена"
        }
        "Up/Down move  Left/Right tab  Enter edit/rebind  Esc close  F10 hide" => {
            "Вверх/вниз пункт  Tab вкладка  Enter изменить  Esc выход  F10 скрыть"
        }
        "Left/Right adjust   Down reset   A/Enter save   B/Esc cancel" => {
            "Влево/вправо угол   Вниз сброс   A/Enter сохранить   B/Esc отмена"
        }
        "Up/Down move   Left/Right page   A/Enter change   B/Esc close   F10 hide" => {
            "Вверх/вниз пункт  Tab вкладка  A/Enter изменить  B/Esc выход  F10 скрыть"
        }
        "No hooks for this build: the title's settings are not changed." => {
            "Версия не поддерживается. Настройки игры не изменены."
        }
        "Could not save settings.ini. Check file access and try again." => {
            "Не удалось сохранить settings.ini. Проверьте права доступа и повторите."
        }
        "Mouse & Keyboard inactive (check Enabled=1 or bindings.ini syntax)." => {
            "Мышь и клавиатура отключены. Проверьте Enabled=1 и синтаксис bindings.ini."
        }
        "Takes effect at once." => "Применяется сразу.",
        "Takes effect at once: the title makes its renderer's resources again." => {
            "Применяется сразу. Игра заново создаст ресурсы рендеринга."
        }
        "Game default" => "Как в игре",
        "Game Default (TAAU)" => "Как в игре (TAAU)",
        "title" => "как в игре",
        "off" => "выкл.",
        "on" => "вкл.",
        "low" => "низкое",
        "medium" => "среднее",
        "high" => "высокое",
        "ultra" => "ультра",
        "auto" => "авто",
        "auto (1.5s)" => "авто (1,5 с)",
        "always" => "всегда",
        "borderless" => "без рамки",
        "windowed" => "в окне",
        "native" => "исходное",
        "ultra quality" => "ультракачество",
        "quality" => "качество",
        "balanced" => "баланс",
        "performance" => "скорость",
        "ultra performance" => "ультраскорость",
        "boost" => "ускорение",
        "full" => "полное",
        "1 level down" => "на уровень ниже",
        "2 levels down" => "на 2 уровня ниже",
        "none" => "нет",
        "keys" => "клавиши",
        "click" => "нажатие",
        "hold" => "удержание",
        "tap" => "частые нажатия A",
        "holda" => "удержание A",
        "no hook of the condition of the settings manager's update" => {
            "нельзя обновить настройки во время игры"
        }
        "none of DLSS, FSR and XeSS is there, or no hook of the title's frame reset" => {
            "нет DLSS, FSR или XeSS либо нельзя перезапустить рендеринг"
        }
        "No effect while HDR10 is inactive." => "Параметр не действует, пока HDR10 выключен.",
        "Rain Fix unavailable. Requires the weather hook for build 1.0.2.1." => {
            "Исправление дождя недоступно. Нужна поддержка погоды для версии 1.0.2.1."
        }
        "Alerts dismissed with F11 for this session." => {
            "Уведомления скрыты клавишей F11 до конца сеанса."
        }
        "Limiter bar hidden with F11; press it again to show." => {
            "Панель скрыта. Нажмите F11 ещё раз, чтобы вернуть её."
        }
        _ => s,
    }
}

pub(super) fn limiter() -> (String, super::Tone) {
    use super::advisor::{self, Diagnosis};
    if !active() {
        return advisor::limiter();
    }
    let diagnosis = advisor::latest().unwrap_or(Diagnosis::Measuring);
    let text = advisor::russian_summary(diagnosis);
    (text, diagnosis.tone())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn russian_locale_tags() {
        for tag in ["ru", "ru-RU", "RU_ru"] {
            assert!(is_ru(tag));
        }
        for tag in ["", "en-US", "rue", "uk-UA"] {
            assert!(!is_ru(tag));
        }
    }

    #[test]
    fn window_modes_and_camera_fit() {
        for mode in ["now: borderless fullscreen", "now: windowed"] {
            assert!(translate(mode).starts_with("Сейчас:"));
        }
        assert!(translate("First-person FOV").chars().count() + 2 < 21);
    }

    #[test]
    fn view_binding_supports_both_label_versions() {
        assert_eq!(translate("Map / View"), "Карта / View");
        assert_eq!(translate("View (Controller)"), "View (геймпад)");
        let about = "Sends the View button using the active controller layout. For Quick Navigation, hold D-Pad Down and press Space to cycle cameras. Press F7 for first-person view.";
        assert!(translate(about).starts_with("Кнопка View"));
        assert!(super::super::wrap(translate(about), 74).len() <= 2);
    }

    #[test]
    fn translations_fit_f10() {
        let check = |label: &str, about: &str| {
            assert!(translate(label).chars().count() < 32, "{label}");
            assert_ne!(translate(about), about, "{label}");
            assert!(
                super::super::wrap(translate(about), 74).len() <= 2,
                "{label}"
            );
        };
        for s in larp_game::settings::SETTINGS {
            check(s.label, s.about);
        }
        for c in super::super::mnk::CONTROLS {
            check(c.label, c.about);
        }
    }
}
