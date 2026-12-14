$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
$src=(Get-Content crates/larp-gpu/src/rt.rs -Raw).Replace("`r","")
$start=$src.IndexOf("fn blas_hash(")
$end=$src.IndexOf("/// The last [",$start)
if($start -lt 0 -or $end -le $start){throw 'Missing index code'}
$code=$src.Substring($start,$end-$start)+@'
fn lookup(table:&[u64], offset:&[u32], mask:u32, key:u64) -> (Option<usize>,usize,bool) {
    let n=table.len()/2;
    let mut reads=0;
    if mask!=0 {
        let mut x=(key as u32)^((key>>32) as u32).wrapping_mul(0x9e3779b9);
        x=(x^(x>>16)).wrapping_mul(0x7feb352d);
        x=(x^(x>>15)).wrapping_mul(0x846ca68b);
        x^=x>>16;
        for i in 0..8 {
            let slot=offset[n+(x.wrapping_add(i)&mask) as usize] as usize;
            if slot==0 {return (None,reads,false);}
            reads+=1;
            if table[2*(slot-1)]==key {return (Some(slot-1),reads,false);}
        }
    }
    let(mut lo,mut hi)=(0,n);
    while lo<hi {
        let mid=(lo+hi)/2;
        reads+=1;
        if table[mid*2]<key {lo=mid+1;}else{hi=mid;}
    }
    ((lo<n && table[lo*2]==key).then_some(lo),reads,true)
}
#[test]
fn compare_to_sorted() {
    let(mut checked,mut probes,mut binary,mut slow)=(0,0,0,0);
    for n in [0,1,63,64,65,257,1024,10000,65536,262144,262145] {
        let mut t=Vec::new();
        let mut offsets=Vec::new();
        for i in 0..n {
            t.push(0x1234_ffff_0000u64+(i as u64)*0x10000);
            t.push(i as u64+1);
            offsets.push(if i%4==0 {u32::MAX} else {i as u32*4});
        }
        let orig=offsets.clone();
        let mask=index_blas(&t,&mut offsets);
        assert_eq!(mask!=0,(64..=262144).contains(&n));
        assert_eq!(&offsets[..n],&orig);
        assert_eq!(lookup(&t,&offsets,mask,0).0,None);
        for i in 0..n {
            let addr=t[2*i];
            let hit=lookup(&t,&offsets,mask,addr);
            assert_eq!(hit.0,Some(i));
            assert_eq!(lookup(&t,&offsets,mask,addr+256).0,None);
            if mask!=0 {
                checked+=1;
                probes+=hit.1;
                binary+=lookup(&t,&offsets,0,addr).1;
                slow+=usize::from(hit.2);
            }
        }
    }
    println!("indexed hits={checked} fallback={slow} table reads indexed={probes} sorted={binary}");
}
#[test]
fn adversarial_collisions() {
    let keys:Vec<u64>=(1u64..).map(|a|a<<8).filter(|a|blas_hash(*a)&127==127).take(65).collect();
    let t:Vec<_>=keys[..64].iter().flat_map(|&a| [a,a+1]).collect();
    let mut offsets=vec![0;64];
    let mask=index_blas(&t,&mut offsets);
    assert_eq!(mask,127);
    for (i,&key) in keys.iter().enumerate(){
        let hit=lookup(&t,&offsets,mask,key);
        assert_eq!(hit.0,(i<64).then_some(i));
        assert_eq!(hit.2,i>=8);
    }
}
'@
Set-Content target/rt_checks.rs $code -Encoding utf8NoBOM
cmd /c 'call "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat" >nul && .local-rustup\toolchains\1.98.1-x86_64-pc-windows-msvc\bin\rustc.exe --edition=2024 --test -O target\rt_checks.rs -o target\rt_checks.exe && target\rt_checks.exe --nocapture'
if ($LASTEXITCODE -ne 0) { throw 'Index verification failed' }
$s=Get-Content crates/larp-gpu/src/rt.rs -Raw
[regex]::Match($s,'(?s)const INSTANCES: &str = r"([^"]+)"').Groups[1].Value | Set-Content target/instances-test.hlsl -Encoding ascii
& 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe' /nologo /T cs_5_1 /E main /Fo target/instances-test.bin target/instances-test.hlsl
if($LASTEXITCODE -ne 0){throw 'shader failed'}
