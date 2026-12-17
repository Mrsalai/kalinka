# The PS5 Pro profile: writes the game's own quality settings (the values of larp-more-better v0.6.0's "PS5 Pro"
# preset) into settings.ini. The upscaler, render scale, frame generation, Reflex and motion blur are left as they
# are. The settings from before are saved beside the file once; -Undo puts them back.
#   powershell -ExecutionPolicy Bypass -File ps5pro.ps1          (close the game first)
#   powershell -ExecutionPolicy Bypass -File ps5pro.ps1 -Undo
param([switch]$Undo, [string]$DataDir = '')
$ErrorActionPreference = 'Stop'
if (-not $DataDir) { $DataDir = if ($env:LARP_DATA_DIR) { $env:LARP_DATA_DIR } else { Join-Path $env:APPDATA 'Vodka\data' } }
$inis = @(Get-ChildItem (Join-Path $DataDir '*\settings.ini') -ErrorAction SilentlyContinue)
if ($inis.Count -eq 0) { Write-Host "No settings.ini under $DataDir. Start the game once, close it, then run this again."; exit 1 }
$ps5 = [ordered]@{
    lighting_quality = 'high'; particle_quality = 'high'; subsurface_scatter_quality = 'high'; tessellation = 'high'
    texture_quality = 'high'; volumetrics_quality = 'medium'; water_quality = 'high'; async_compute_enabled = 'off'
    damage_models_enabled = 'on'; decal_quality = 'high'; decoration_resolution_shift = '0'; deepsurface_quality = 'high'
    fur_display_quality = 'high'; hair_gpu_memory_budget = 'high'; hair_simulation_quality = 'high'
    texture_streaming_quality = 'medium'; ped_max_texture_quality = 'high'; ped_prop_max_texture_quality = 'high'
    pom_quality = 'high'; shadow_alpha_shadow_quality = 'high'; shadow_alpha_tinted_shadows = 'on'
    shadow_grass_shadows = 'high'; shadow_long_shadows = 'on'; shadow_particle_shadows = 'on'
    tree_tessellation_enabled = 'on'; vehicle_max_texture_quality = 'ultra'; vehicle_hd_count = '2'
    volumetrics_lighting_quality = 'medium'; volumetrics_raymarch_resolution_unclamped = 'on'
    water_lighting_quality = 'high'; water_simulation_quality = 'high'; water_surface_wave_sim_quality = 'high'
    weapon_max_texture_quality = 'medium'; map_msaa = 'on'; vrs_enabled = 'off'; timecycle_quality = 'medium'
    bvh_quality = 'ultra'; rt_directional_shadows = 'low'; rt_lod_light_shadows = 'on'; rt_dynamic_shadows = 'on'
    global_illumination_quality = 'high'; reflection_quality = 'high'; mirror_quality = 'high'
    directional_shadow_quality = 'high'; local_shadow_quality = 'high'; shadow_soft_shadows = 'high'
    directional_screen_space_shadow_quality = '2'
}
foreach ($ini in $inis) {
    $was = $ini.FullName + '.before-ps5pro'
    if ($Undo) {
        if (Test-Path $was) { Move-Item $was $ini.FullName -Force; Write-Host "PS5 Pro profile off: $($ini.FullName) is as it was before" }
        else { Write-Host "Nothing to undo for $($ini.FullName)" }
        continue
    }
    if (-not (Test-Path $was)) { Copy-Item $ini.FullName $was }
    $text = [IO.File]::ReadAllText($ini.FullName)
    foreach ($k in $ps5.Keys) {
        $line = "(?m)^$k[ \t]*=.*$"
        if ($text -match $line) { $text = [regex]::Replace($text, $line, "$k = $($ps5[$k])") }
        elseif ($text -match '(?m)^\[untested\][ \t]*\r?$') { $text = [regex]::Replace($text, '(?m)^\[untested\][ \t]*\r?$', "[untested]`n$k = $($ps5[$k])") }
        else { $text = $text.TrimEnd() + "`n$k = $($ps5[$k])`n" }
    }
    [IO.File]::WriteAllText($ini.FullName, $text)
    Write-Host "PS5 Pro profile written to $($ini.FullName) (the settings from before: $was)"
}
