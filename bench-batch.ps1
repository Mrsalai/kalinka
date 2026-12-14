$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
function Get-Section([string]$Source,[string]$Start,[string]$End) {
    $i=$Source.IndexOf($Start)
    $j=$Source.IndexOf($End,$i)
    if($i -lt 0 -or $j -le $i){throw "Missing source span $Start"}
    $Source.Substring($i,$j-$i)
}
$pieces=Get-Content -Raw crates/larp-gpu/src/pieces.rs
$mips=Get-Content -Raw crates/larp-gpu/src/mips.rs
$pager=Get-Content -Raw crates/larp-gpu/src/pager.rs
$code="use std::{collections::{BTreeMap,HashMap},hint::black_box,time::Instant}; const UNITS:u32=1048576; const REACH:usize=65536;`n"
$code+=Get-Section $pieces 'struct FreeRuns {' 'static SAID_SLOTS:'
$code+=Get-Section $pieces 'fn clean_buckets(' '/// The streaming allocator takes'
$code+=Get-Section $mips 'fn cover(' '/// A storage request into'
$code+=Get-Section $pager 'fn page_masks(' 'static STATE:'
$code+='struct State { kept_bits: Vec<u64>, kept:u32 } fn keep_pages()->u32 { 4096 } impl State { fn decommit_at(_:usize,_:u32,_:u32){panic!()}'
$code+=Get-Section $pager '    fn let_go_at(' '    fn address(&self, page:'
$code+='}'
$oldMips=(git show HEAD:crates/larp-gpu/src/mips.rs) -join "`n"
$oldPager=(git show HEAD:crates/larp-gpu/src/pager.rs) -join "`n"
$code+='mod old { use super::*;'
$code+=(Get-Section $oldMips 'fn cover(' '/// A storage request into').Replace('fn cover(', 'pub fn cover(')
$code+='pub struct State { pub kept_bits: Vec<u64>, pub kept:u32 } impl State { fn decommit_at(_:usize,_:u32,_:u32){panic!()}'
$code+=(Get-Section $oldPager '    fn let_go_at(' '    fn address(&self, page:').Replace('    fn ','    pub fn ')
$code+='}}'
$code+=Get-Content -Raw batch-checks.rs
Set-Content target/batch_checks.rs $code -Encoding utf8NoBOM
cmd /c 'call "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat" >nul && .local-rustup\toolchains\1.98.1-x86_64-pc-windows-msvc\bin\rustc.exe --edition=2024 -C target-cpu=x86-64-v3 -O target\batch_checks.rs -o target\batch_checks.exe && target\batch_checks.exe'
if($LASTEXITCODE -ne 0){throw 'Batch checks failed'}
