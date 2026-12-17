//! Display strings only. Setting keys and bindings on disk stay unchanged.
//! Shared descriptions follow launcher/src/locales/zh-CN.ts.

#[rustfmt::skip]
pub(super) fn entry(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "resolution" => ("分辨率", "设置游戏窗口和渲染输出的尺寸。"),
        "display_mode" => ("窗口模式", "无边框模式（默认）铺满显示器，支持 Direct Flip 和快速 Alt+Tab；窗口化模式使用可移动的标准窗口。游戏内按 Alt+Enter 切换。"),
        "hdr" => ("HDR10", "HDR10 输出（BT.2020 PQ）。需要为显示器启用 Windows HDR，否则自动回退到 SDR。"),
        "hdr_peak_brightness" => ("HDR 峰值亮度", "HDR 最亮高光的亮度，单位为尼特。请设为显示器的峰值亮度，游戏默认 1000。"),
        "hdr_black_level" => ("HDR 黑色电平", "调整 HDR 阴影暗度。数值越低，黑色越深。默认 50。"),
        "hdr_brightness" => ("HDR 亮度", "调整 HDR 画面整体亮度。高光不超过峰值亮度，默认 50。"),
        "hdr_paper_white" => ("HDR 界面亮度", "调整 HDR 下的 HUD、游戏菜单及 F9 和 F10 面板亮度，默认 150 尼特。"),
        "frame_rate" => ("帧率上限", "游戏目标帧率，决定每帧间隔和游戏时钟的最小步长。"),
        "upscaler" => ("超分辨率", "游戏默认使用 TAAU，输出 1920x1080 时以 1280x720 渲染。选择 DLSS、FSR 或 XeSS 可调整渲染比例。"),
        "upscaler_mode" => ("超分辨率模式", "Series S 默认使用质量模式（1080p 下以 720p 渲染），Series X 默认性能模式。Series S 实验性支持原生 DLAA，最高 2560x1440。"),
        "upscaler_sharpening" => ("超分辨率锐化", "设置放大后画面的锐化强度。DLSS 可用 AMD RCAS 或 CAS，FSR 使用内置 RCAS，游戏自带超分辨率不进行此锐化。"),
        "upscaler_sharpener" => ("DLSS 锐化滤镜", "选择可抑制振铃、减少噪点的 AMD RCAS（默认），或增强细节对比度的 AMD CAS。可即时切换。"),
        "ray_reconstruction" => ("光线重建", "用 DLSS 对光线追踪反射和阴影降噪。需要 nvngx_dlssd.dll。游戏的空间滤镜在启动时配置。"),
        "neural_rendering" => ("神经渲染（DLSS 5）", "默认关闭。需原生 Windows 和超分辨率，请在系统页获取运行库。RTX 50 用 NVIDIA 签名版 NGX，RTX 20/30/40 用哈希校验版 openNR。"),
        "neural_rendering_scale" => ("神经渲染分辨率", "降低模型分辨率可减轻 GPU 负载，但会损失细节。显示分辨率不变。"),
        "frame_generation" => ("帧生成", "在两帧间插入 1 到 3 帧（2x 到 4x）。需 DLSS、FSR 或 XeSS 超分辨率。FSR 仅 2x，XeSS 在 Intel Arc 上最高 4x，其他显卡为 2x。"),
        "frame_generator" => ("帧生成技术", "DLSS 需 RTX 40/50 或 MFG-Unlocker。FSR 支持 2x。XeSS 需 xess 目录下的 libxess_fg.dll 和 libxell.dll，重启生效。"),
        "reflex" => ("NVIDIA Reflex", "减少输入延迟；增强还会维持显卡的高频率。适用于 NVIDIA 显卡。"),
        "frame_warp" => ("Reflex 2 帧变换", "实验功能，默认关闭。按瞄准方向调整视图。需 RTX、nvngx_latewarp.dll 和超分辨率。可单用或搭配 DLSS 帧生成，不支持 FSR/XeSS 帧生成。"),
        "frame_warp_reach" => ("帧变换最大旋转角度", "帧变换允许的旋转角度。第三人称、驾驶或低帧率时会减小。超过 1.9 度会加重边缘拖影。"),
        "texture_detail" => ("纹理细节", "将游戏请求的流送纹理降低一或两级，可节省显存。可在 F9 性能面板查看显存占用。"),
        "depth_of_field" => ("景深", "实验功能。关闭后不使用景深模糊，画面始终清晰。"),
        "first_person" => ("第一人称视角", "步行和驾驶时使用角色视角，也可按 F7 切换。仅支持游戏版本 1.0.2.1。"),
        "first_person_fov" => ("第一人称视野", "16:9 下的基础水平视野角度。仍可正常变焦。"),
        "vignette" => ("暗角", "实验功能。关闭后画面角落不再变暗，但最终渲染稍慢。"),
        "aim_vignette" => ("瞄准与高速移动暗角", "实验功能，仅支持游戏版本 1.0.2.1。关闭后瞄准或快速移动时没有额外暗角，曝光也不会随之变化。"),
        "dark_edges" => ("屏幕边缘暗化", "实验功能，仅部分生效。关闭后不再暗化屏幕上下及两侧；若出现方块伪影，请重新开启。"),
        "heat_haze" => ("热浪", "实验功能。关闭后跳过热浪扭曲效果，但保留天空和大气效果。"),
        "draw_scale" => ("绘制距离比例", "调整物体和草地细节距离。低于 100% 会剔除更多小物体，减少 CPU 绘制调用。"),
        "crowd_density" => ("行人密度", "实时调整行人和场景生成密度（0% 到 150%），降低 CPU 的 AI 和绘制负载。仅限 1.0.2.1。"),
        "traffic_density" => ("车流密度", "实时调整行驶和停放车辆的生成密度（0% 到 150%），降低 CPU 模拟和绘制负载。仅限 1.0.2.1。"),
        "scaling_mode" => ("游戏渲染比例", "游戏自身渲染尺寸与输出尺寸的比例。启用 DLSS 或 FSR 后，改用所选超分辨率模式的渲染比例。"),
        "taa" => ("时域抗锯齿", "游戏自带时域抗锯齿。0 为关闭，大于 0 为开启，游戏默认值为 1。"),
        "motion_blur" => ("动态模糊", "设置游戏自带的动态模糊。"),
        "motion_blur_limit" => ("动态模糊上限", "限制模糊轨迹的最大长度，游戏默认值为 16。"),
        "motion_blur_scale" => ("动态模糊强度", "乘在模糊轨迹长度上的系数，游戏默认值为 1。"),
        "gamma" => ("伽马", "调整画面的伽马。游戏默认设置为 15，对应伽马 2.4（设置值 x 0.0533 + 1.6）。"),
        "sync_interval" => ("垂直同步间隔", "画面刷新间隔。仅当帧率上限为 0 时决定帧率。"),
        "rain_fix" => ("覆盖降雨修复设置（F10）", "默认跟随启动器。选择开启或关闭会立即覆盖设置。任务和过场动画保留各自的降雨效果。"),
        "panel_scale" => ("性能监控面板大小", "调整 F9 性能面板及文字大小。过大时会自动缩小以适应屏幕。"),
        "perf_alerts" => ("性能提醒", "自动模式仅在显存、内存或着色器编译影响帧率时提醒，按 F11 隐藏。始终显示模式会在顶部显示帧率瓶颈。关闭则不提醒。"),
        "left_stick_sensitivity" => ("左摇杆灵敏度", "仅限手柄。低于 100% 时，即使推到底也会减慢移动和转向速度。"),
        "left_stick_curve" => ("左摇杆曲线", "仅限手柄。二次曲线让小幅操作更柔和，推到底时仍可达到最大输出。"),
        "right_stick_sensitivity" => ("右摇杆灵敏度", "仅限手柄。低于 100% 时，即使推到底也会减慢镜头转速。"),
        "right_stick_curve" => ("右摇杆曲线", "仅限手柄。二次曲线让小幅操作更柔和，推到底时仍可达到最大输出。"),
        "desired_fps" => ("目标帧率", "游戏与帧率上限一同保存的另一个帧率值，尚未发现读取此值的代码。"),
        "directional_shadow_quality" => ("阳光阴影质量", "调整太阳光产生的阴影质量。"),
        "global_illumination_quality" => ("全局光照质量", "调整全局光照质量。"),
        "graphics_quality_preset" => ("画质预设", "游戏的图形预设编号，尚未发现读取此值的代码。"),
        "lighting_quality" => ("光照质量", "调整光照质量。"),
        "local_shadow_quality" => ("局部阴影质量", "调整局部光源的阴影质量。"),
        "mirror_quality" => ("镜子画质", "调整镜面反射质量。"),
        "particle_quality" => ("粒子质量", "调整粒子效果质量。"),
        "reflection_quality" => ("反射质量", "调整反射质量。"),
        "subsurface_scatter_quality" => ("次表面散射", "调整皮肤等材质的次表面散射质量。"),
        "tessellation" => ("曲面细分", "调整曲面细分级别。"),
        "texture_quality" => ("纹理质量", "纹理质量，尚未发现读取此值的代码。"),
        "volumetrics_quality" => ("体积效果质量", "调整雾和光束等体积效果的质量。"),
        "water_quality" => ("水体质量", "调整水面质量。"),
        "async_compute_enabled" => ("异步计算", "允许游戏在异步计算队列上运行任务。"),
        "alpha_transmission" => ("薄面透光", "调整树叶、布料等薄表面的透光质量。"),
        "bvh_quality" => ("光追结构质量", "调整光线追踪加速结构的质量。"),
        "damage_models_enabled" => ("损伤模型", "车辆和物体的损坏模型。"),
        "decal_quality" => ("贴花质量", "调整贴花质量。"),
        "decoration_resolution_shift" => ("装饰物纹理偏移", "装饰纹理的分辨率按 2 的幂降低。"),
        "deepsurface_quality" => ("深层表面质量", "调整雪、泥和沙等可变形表面的质量。"),
        "directional_screen_space_shadow_quality" => ("屏幕空间阳光阴影", "调整太阳光的屏幕空间阴影质量。"),
        "fur_display_quality" => ("毛皮渲染质量", "调整毛发的显示质量。"),
        "grass_lod" => ("草地细节显示距离", "调整草地细节距离的缩放比例。"),
        "hair_gpu_memory_budget" => ("毛发内存预算", "显卡上分配给头发的显存预算。"),
        "hair_simulation_quality" => ("毛发模拟质量", "调整头发模拟质量。"),
        "lod_scale" => ("物体细节显示距离", "调整物体细节距离的缩放比例。"),
        "tex_lod_scale_global" => ("纹理显示距离（全部）", "所有纹理的细节距离比例。"),
        "tex_lod_scale_mat_high" => ("纹理显示距离（高品质材质）", "高细节材质的纹理细节距离比例。"),
        "tex_lod_scale_mat_med" => ("纹理显示距离（中等品质材质）", "中等细节材质的纹理细节距离比例。"),
        "tex_lod_scale_mat_low" => ("纹理显示距离（低品质材质）", "低细节材质的纹理细节距离比例。"),
        "tex_lod_scale_buildings" => ("纹理显示距离（建筑）", "建筑的纹理细节距离比例。"),
        "tex_lod_scale_objects" => ("纹理显示距离（物体）", "物体的纹理细节距离比例。"),
        "tex_lod_scale_hd" => ("纹理显示距离（HD 模型）", "高细节模型的纹理细节距离比例。"),
        "tex_lod_scale_orphan_hd" => ("纹理显示距离（独立 HD）", "没有父级的高细节模型的纹理细节距离比例。"),
        "tex_lod_scale_lod" => ("纹理显示距离（远景）", "远景模型的纹理细节距离比例。"),
        "tex_lod_scale_slod1" => ("纹理显示距离（远距 1）", "1 级远景模型的纹理细节距离比例。"),
        "tex_lod_scale_slod2" => ("纹理显示距离（远距 2）", "2 级远景模型的纹理细节距离比例。"),
        "tex_lod_scale_slod3" => ("纹理显示距离（远距 3）", "3 级远景模型的纹理细节距离比例。"),
        "tex_lod_scale_slod4" => ("纹理显示距离（远距 4）", "4 级远景模型的纹理细节距离比例。"),
        "small_cull_threshold" => ("小物体剔除尺寸阈值", "不绘制小于此尺寸的物体。"),
        "max_tex_upgrades_per_frame" => ("每帧升级的纹理数", "每帧允许提升纹理细节的次数上限。"),
        "texture_streaming_quality" => ("纹理流送质量", "调整流送纹理的质量。"),
        "lens_flares_screen_res_div_exponent" => ("镜头光晕分辨率偏移", "镜头光晕的分辨率按屏幕分辨率的 2 的幂次降低。"),
        "ped_max_texture_quality" => ("角色纹理上限", "人物的最高纹理质量。"),
        "ped_prop_max_texture_quality" => ("角色道具纹理上限", "人物配饰的最高纹理质量。"),
        "pom_quality" => ("视差遮蔽质量", "调整视差遮蔽贴图的质量。"),
        "rt_directional_shadows" => ("光追阳光阴影", "光线追踪生成的太阳阴影。"),
        "rt_local_shadows" => ("光追局部阴影", "光线追踪生成的局部光源阴影。"),
        "rt_lod_light_shadows" => ("光追远处灯光", "光线追踪生成的远距离光源阴影。"),
        "rt_dynamic_shadows" => ("光追动态阴影", "光线追踪生成的移动物体阴影。"),
        "shadow_alpha_shadow_quality" => ("透明物体阴影质量", "调整半透明表面投射的阴影质量。"),
        "shadow_alpha_tinted_shadows" => ("透明物体彩色阴影", "半透明表面投射的带色阴影。"),
        "shadow_grass_shadows" => ("草地阴影", "调整草地阴影质量。"),
        "shadow_long_shadows" => ("长阴影", "启用拉长的阴影。"),
        "shadow_particle_shadows" => ("粒子阴影", "粒子投射的阴影。"),
        "shadow_soft_shadows" => ("柔和阴影", "调整软阴影效果。"),
        "sharpen_intensity" => ("锐化强度（高级）", "高级设置中的另一项锐化强度，尚未发现读取此值的代码。"),
        "ssro_sample_count" => ("屏幕空间采样数", "屏幕空间反射和遮蔽的采样数。"),
        "transfer_queues_enabled" => ("传输队列", "允许游戏使用传输队列。"),
        "tree_quality" => ("树木质量", "调整树木质量。"),
        "tree_tessellation_enabled" => ("树木曲面细分", "对树木进行曲面细分。"),
        "imposter_quality" => ("远景替身贴图质量", "调整用于代替远景物体的平面模型的质量。"),
        "vehicle_lod_bias" => ("载具细节级别偏移", "调整载具的细节级别偏差。"),
        "vehicle_max_texture_quality" => ("载具纹理上限", "载具的最高纹理质量。"),
        "vehicle_hd_count" => ("高细节载具", "可同时以高细节渲染的载具数量。"),
        "volumetrics_lighting_quality" => ("体积光质量", "调整体积效果的光照质量。"),
        "volumetrics_raymarch_resolution_unclamped" => ("全分辨率体积效果", "体积效果的光线步进不限制分辨率。"),
        "water_lighting_quality" => ("水面光照质量", "调整水面的光照质量。"),
        "water_reflection_res_x" => ("水面反射宽度", "水面反射的渲染宽度。"),
        "water_reflection_res_y" => ("水面反射高度", "水面反射的渲染高度。"),
        "water_reflection_ssr" => ("水面屏幕空间反射", "在水面上使用屏幕空间反射。"),
        "water_simulation_quality" => ("水体模拟质量", "调整水面模拟质量。"),
        "water_surface_wave_sim_quality" => ("水波模拟", "调整水面波浪的模拟质量。"),
        "water_tessellation_quality" => ("水面曲面细分", "调整水面的曲面细分质量。"),
        "weapon_max_texture_quality" => ("武器纹理上限", "武器的最高纹理质量。"),
        "world_height_shadow_quality" => ("高度图阴影质量", "调整场景高度图阴影的质量。"),
        "map_msaa" => ("地图多重采样", "对地图进行多重采样。"),
        "vrs_enabled" => ("可变速率着色", "启用可变速率着色。"),
        "timecycle_quality" => ("时段变化效果质量", "调整随时段变化的画面效果的质量。"),
        "manual_mip_bias" => ("纹理级别偏移", "手动设置纹理级别偏差。负值更清晰，正值更模糊。"),
        "MoveUp" => ("前进 / 油门 (LS 上)", "步行时前进，启用键盘驾驶后可加速。"),
        "MoveDown" => ("后退 / 刹车 (LS 下)", "步行时后退，启用键盘驾驶后可刹车或倒车。"),
        "MoveLeft" => ("左移 / 左转", "左摇杆向左。"),
        "MoveRight" => ("右移 / 右转", "左摇杆向右。"),
        "Sprint" => ("自动冲刺（可选）", "移动时按冲刺模式自动冲刺。默认未绑定，A 键默认对应 Shift 和 Enter。"),
        "RT" => ("射击 / 右扳机", "按住 O 半按 RT，非双键提示或驾驶时加按 Alt。主键盘 9/0 减小或增大力度，松开 O 重置。仅限空闲键。"),
        "LT" => ("瞄准 / 左扳机", "按住 U 半按 LT，非双键提示或驾驶时加按 Alt。主键盘 7/8 减小或增大力度，松开 U 重置。仅限空闲键。"),
        "A" => ("冲刺 / 确认 (A)", "Xbox A 键，用于冲刺、跑步、加速游泳及菜单确认。默认 Shift 和 Enter。"),
        "B" => ("装弹 / 取消 (B)", "Xbox B 键，用于装弹、取消和返回。"),
        "X" => ("跳跃 / 近战 (X)", "Xbox X 键，用于跳跃、攀爬、船只跳跃、自动驾驶、按住方向下时切换镜头及驾驶时切换武器。"),
        "Y" => ("上下车 (Y)", "Xbox Y 键。"),
        "LB" => ("武器轮盘 / 装备 (LB)", "Xbox 左肩键。"),
        "RB" => ("掩护 / 车内开火 (RB)", "Xbox 右肩键。"),
        "LS" => ("蹲下 / 起落架 (LS)", "步行时蹲下。驾驶时 Shift/Ctrl 控制倾斜，飞行时优先使用专用俯仰键。"),
        "RS" => ("向后看 (RS)", "按下 Xbox 右摇杆。"),
        "Focus" => ("专注 / 特殊能力 (LS+RS)", "一键同时按下左右摇杆。"),
        "Menu" => ("暂停 / 菜单 (Start)", "打开暂停菜单。"),
        "View" => ("地图 / 视图", "按视图键打开地图。按住方向键下，再按空格切换镜头。按 F7 切换第一人称。"),
        "DpadUp" => ("方向键上（手机）", "方向键上，打开手机。"),
        "DpadDown" => ("方向键下", "按住打开快速导航，同时按空格切换镜头。"),
        "DpadLeft" => ("方向键左", "打开载具菜单。"),
        "DpadRight" => ("方向键右 / 互动", "情境互动或打开伙伴菜单。"),
        "Horn" => ("喇叭", "驾驶时鸣笛。Ctrl 和 Shift 默认用于倾斜。"),
        "Handbrake" => ("手刹 (A)", "启用键盘驾驶时使用陆地载具手刹。船只仍用空格跳跃。"),
        "AircraftYawLeft" => ("飞机左偏航 (X)", "启用键盘驾驶时向左偏航。用 Q 偏航时，空格对应 RB 开火。"),
        "AircraftYawRight" => ("飞机右偏航 (B)", "启用键盘驾驶时向右偏航。默认 E，按 Delete 禁用。"),
        "AircraftPitchForward" => ("机头下俯", "压低机头。绑定两个俯仰方向后可用前进和后退控制油门。"),
        "AircraftPitchBack" => ("机头上仰", "抬高机头。清除任一俯仰绑定即可恢复用前进和后退控制俯仰。"),
        "AircraftGear" => ("起落架 (LS)", "驾驶飞行器时收放起落架，优先于快速投掷。"),
        "Headlights" => ("车灯（原生）", "开关车灯且不低头。需开启原生 PC 操作。"),
        "QuickThrow" => ("快速投掷 / 引爆", "瞄准时快速投掷或引爆炸药。需开启原生 PC 操作。"),
        "SwitchShoulder" => ("瞄准时换肩", "步行瞄准时切换肩侧且不跳跃。需开启原生 PC 操作。"),
        "Dive" => ("潜水（原生）", "游泳时潜入水下。需开启原生 PC 操作。"),
        "VehicleAim" => ("载具内瞄准", "在车船上瞄准且不刹车也不打开武器轮盘。需开启原生 PC 操作。"),
        "RightStickMouse" => ("鼠标模拟右摇杆", "NativeAim=1 时按住此键，用鼠标稳定模拟 360 度右摇杆操作，可用于接线、开锁和钓鱼。"),
        "LookUp" => ("右摇杆上（小游戏）", "键盘模拟右摇杆向上。驾驶时按住鼠标右摇杆修饰键（默认 Alt）可使用完整 WASD。"),
        "LookDown" => ("右摇杆下（小游戏）", "键盘模拟右摇杆向下，用于接线或开锁。"),
        "LookLeft" => ("右摇杆左（小游戏）", "键盘模拟右摇杆向左，用于接线或开锁。"),
        "LookRight" => ("右摇杆右（小游戏）", "键盘模拟右摇杆向右，用于接线或开锁。"),
        "AimSensitivity" => ("瞄准灵敏度", "鼠标原生 1:1 灵敏度（弧度/计数）。按 [ 或 ] 实时调整。"),
        "StickSensitivity" => ("鼠标模拟摇杆灵敏度", "鼠标模拟右摇杆的速度，用于武器轮盘和按住 Alt 时。"),
        "InvertY" => ("反转 Y 轴", "反转 1:1 鼠标瞄准的垂直方向。"),
        "SprintMode" => ("冲刺模式", "可选自动冲刺方式。连按或按住 A，标准 FPS 布局可单击或按住 LS。"),
        "KeyboardDriving" => ("键盘驾驶", "W/S 加速或刹车，Shift/Ctrl 倾斜或俯仰，空格手刹或船跳，Q/E 偏航，G 起落架。F5 切换。"),
        "VehicleAutoCenter" => ("载具镜头自动回正", "自动模式下鼠标操作后延迟 1.5 秒回正。关闭则永不回正，开启则保持原版行为。按 F8 循环切换。"),
        "NativeActions" => ("原生 PC 操作", "滚轮换武器，H 车灯，G 快速投掷，X 换肩，Ctrl 潜水，鼠标右键车内瞄准。"),
        "WheelWeaponSwitch" => ("滚轮切换武器", "步行时滚动切换武器，也可切换武器轮盘内的物品。不影响地图缩放和菜单。"),
        "AutoPadLayout" => ("自动适配手柄布局", "根据手柄布局调整步行按键。关闭后使用自定义映射。"),
        "PromptStyle" => ("按键提示", "图标样式可选自动（使用 bindings.ini 时显示 PC 键帽）、键盘、Xbox 或 PlayStation。"),
        "ResetDefaults" => ("重置键鼠设置", "将 bindings.ini 中的键鼠设置和按键绑定全部恢复为默认值。"),
        _ => return None,
    })
}

pub(super) fn text(s: &str) -> &str {
    match s {
        "Settings" => "设置",
        "Picture" => "画面",
        "HDR & FX" => "HDR 与特效",
        "Untested" => "未测试",
        "Controls" => "控制",
        "Limiter:" => "瓶颈:",
        "now" => "立即",
        "now, resets" => "立即重建",
        "next start" => "下次启动",
        "environment" => "环境变量",
        "rebind" => "重新绑定",
        "listening" => "等待输入",
        "[ Press key... ]" => "[ 请按键... ]",
        "[Reset]" => "[重置]",
        "press Enter" => "按 Enter",
        "Controller and Mouse & Keyboard (use Classic for mouse input)." => {
            "手柄及键鼠设置（使用鼠标请选择经典布局）。"
        }
        "Display, performance, upscaling, and world density." => "显示、性能、超分辨率和场景密度。",
        "HDR, camera, screen effects, and overlay options." => "HDR、镜头、画面特效和性能面板。",
        "Read by the title; their effect on this host is not known." => {
            "游戏会读取这些设置，但在本机上的效果尚未验证。"
        }
        "Saved to settings.ini. Applies during gameplay. Menus always use the original stick response." => {
            "保存到 settings.ini，在游戏中生效。菜单始终使用原始摇杆响应。"
        }
        "Press any keyboard key or Mouse1..Mouse5 to bind. Esc cancels; Delete clears." => {
            "按键盘任意键或鼠标键 1 到 5 进行绑定。Esc 取消，Delete 清除。"
        }
        "Applies immediately and saves to bindings.ini. Hotkeys: F5 on-foot, F6 cursor, F8 auto-center, [/] sens." => {
            "立即生效并保存到 bindings.ini。F5 步行，F6 光标，F8 自动回正，[ 和 ] 调节灵敏度。"
        }
        "Inactive: Mouse & Keyboard disabled (LARP_MNK=0, Enabled=0, or invalid bindings.ini)." => {
            "键鼠已禁用（LARP_MNK=0、Enabled=0 或 bindings.ini 无效）。"
        }
        "Press key or Mouse1-5   Esc cancel   Delete clear" => {
            "按键或鼠标键 1 到 5   Esc 取消   Delete 清除"
        }
        "Left/Right choose   A/Enter set   B/Esc cancel" => "左右选择   A/Enter 确认   B/Esc 取消",
        "Up/Down move  Left/Right tab  Enter edit/rebind  Esc close  F10 hide" => {
            "上下移动   左右翻页   Enter 编辑或绑定   Esc 关闭   F10 隐藏"
        }
        "No hooks for this build: the title's settings are not changed." => {
            "此版本缺少挂钩，游戏设置保持不变。"
        }
        "Left/Right adjust   Down reset   A/Enter save   B/Esc cancel" => {
            "左右调节   下键重置   A/Enter 保存   B/Esc 取消"
        }
        "Up/Down move   Left/Right page   A/Enter change   B/Esc close   F10 hide" => {
            "上下移动   左右翻页   A/Enter 修改   B/Esc 关闭   F10 隐藏"
        }
        "Rebind cancelled." => "已取消重新绑定。",
        "Mouse & Keyboard inactive (check Enabled=1 or bindings.ini syntax)." => {
            "键鼠未启用，请检查 Enabled=1 或 bindings.ini 语法。"
        }
        "Could not save settings.ini. Check file access and try again." => {
            "无法保存 settings.ini，请检查文件访问权限后重试。"
        }
        "No effect while HDR10 is inactive." => "未启用 HDR10 时无效。",
        "Game default" => "游戏默认",
        "Game Default (TAAU)" => "游戏默认 (TAAU)",
        "title" => "游戏",
        "default" => "默认",
        "off" => "关",
        "on" => "开",
        "auto" => "自动",
        "always" => "始终显示",
        "linear" => "线性",
        "quadratic" => "二次曲线",
        "borderless" => "无边框",
        "windowed" => "窗口化",
        "native" => "原生",
        "low" => "低",
        "medium" => "中",
        "high" => "高",
        "ultra" => "极高",
        "ultra quality" => "超高质量",
        "quality" => "质量",
        "balanced" => "平衡",
        "performance" => "性能",
        "ultra performance" => "超高性能",
        "boost" => "增强",
        "full" => "完整",
        "tap" => "连按 A",
        "holda" => "按住 A",
        "click" => "单击 LS",
        "hold" => "按住 LS",
        "keys" => "键盘",
        "none" => "无",
        "auto (1.5s)" => "自动 (1.5 秒)",
        "the title makes its window and back buffers at this size once, at start" => {
            "下次启动时生效。游戏仅在启动时按所选尺寸创建窗口和后备缓冲区。"
        }
        "the title queries HDR capability once at startup" => {
            "下次启动时生效。游戏仅在启动时检测 HDR 支持。"
        }
        "the title's shaders are translated with it once, at start" => {
            "下次启动时生效。游戏仅在启动时按此设置翻译着色器。"
        }
        "the title's code is patched for it once, before it runs" => {
            "下次启动时生效。此补丁仅在游戏运行前应用。"
        }
        "a crash was reported after changing reflections during play" => {
            "下次启动时生效。曾有玩家在游戏中修改反射设置后发生崩溃。"
        }
        "no hook of the condition of the settings manager's update" => {
            "下次启动时生效。缺少设置管理器的更新挂钩。"
        }
        "none of DLSS, FSR and XeSS is there, or no hook of the title's frame reset" => {
            "下次启动时生效。DLSS、FSR 和 XeSS 均不可用，或缺少帧重置挂钩。"
        }
        "Stick response inactive on this build. Your choices are saved." => {
            "此版本不支持摇杆响应调整。设置已保存。"
        }
        "Rain Fix unavailable. Requires the weather hook for build 1.0.2.1." => {
            "降雨修复不可用。需要 1.0.2.1 版本的天气挂钩。"
        }
        "now: borderless fullscreen" => "当前模式为无边框全屏。",
        "now: windowed" => "当前模式为窗口化。",
        "Requested, but Windows HDR is off on this display (running SDR)." => {
            "此显示器未启用 Windows HDR，当前以 SDR 运行。"
        }
        "FSR's own sharpening (RCAS)." => "使用 FSR 内置锐化 (RCAS)。",
        "The title's own upscaler is not sharpened." => "游戏自带超分辨率不使用锐化。",
        "Enable DLSS, FSR or XeSS upscaling to use Neural Rendering." => {
            "启用 DLSS、FSR 或 XeSS 超分辨率后可使用神经渲染。"
        }
        "Waiting for depth and motion vectors from DLSS, FSR or XeSS." => {
            "等待 DLSS、FSR 或 XeSS 提供深度和运动矢量。"
        }
        "Paused for GPU memory. Waiting for 300 stable frames." => {
            "因显存不足暂停。等待连续 300 帧稳定后恢复。"
        }
        "Paused: openNR conflicts with DLSS FG and MFG Unlocker." => {
            "已暂停。openNR 与 DLSS 帧生成和 MFG Unlocker 冲突。"
        }
        "Paused while XeSS frame generation uses Intel XeLL." => {
            "XeSS 帧生成使用 Intel XeLL 时暂停。"
        }
        "Given to the driver at the title's next frame." => "下一帧提交给驱动程序。",
        "The driver refused the mode." => "驱动程序拒绝此模式。",
        "Unavailable (NGX SuperSamplingDenoising missing; check bin/dlss/nvngx_dlssd.dll)." => {
            "缺少 NGX 降噪组件，请检查 bin/dlss/nvngx_dlssd.dll。"
        }
        "Fell back to DLSS SR after driver refusals." => "驱动程序拒绝后已回退到 DLSS SR。",
        "Off (DLSS Super Resolution active)." => "已关闭，DLSS 超分辨率正在运行。",
        "On (waiting for G-buffer pass)." => "已开启，等待 G-buffer 渲染。",
        "Waits for the title's frame reset." => "等待游戏重置帧。",
        "Taken at the next start." => "下次启动时生效。",
        "Series S native mode unavailable. Using Quality." => {
            "Series S 原生模式不可用，已使用质量模式。"
        }
        _ => s,
    }
}
