# psgen.py <ps.dxil> <outdir>: from a pixel shader's DXIL signature, write a matching pass-through
# vertex shader (vs.hlsl) and a pipeline state (state.gpso), so dx12_backend can compile the pair
# offline. Prints nothing on success; exits 2 when the signature can't be matched.
import re, subprocess, sys, os
DXC = os.environ.get("DXC", "dxc")
ps, out = sys.argv[1], sys.argv[2]
os.makedirs(out, exist_ok=True)
dump = subprocess.run([DXC, '-dumpbin', ps], capture_output=True, text=True, errors='replace').stdout
def table(title):
    m = re.search(r'; ' + title + r':\n;\n; Name.*\n; -+.*\n((?:; .*\n)*?);\n', dump)
    rows = []
    if not m:
        return rows
    for l in m.group(1).splitlines():
        f = l[1:].split()
        if len(f) >= 6:
            rows.append(f)
    return rows
ins = table('Input signature')
outs = table('Output signature')
# interpolation modes: the PSV table (Name Index InterpMode DynIdx)
interp = {}
m = re.search(r'; Input signature:\n;\n; Name\s+Index\s+InterpMode.*\n; -+.*\n((?:; .*\n)*?);', dump)
if m:
    for l in m.group(1).splitlines():
        f = l[1:].split()
        if len(f) >= 3:
            interp[(f[0], f[1])] = f[2]
SYS_PS_ONLY = {'SV_PrimitiveID', 'SV_IsFrontFace', 'SV_SampleIndex', 'SV_Coverage', 'SV_InnerCoverage', 'SV_Barycentrics',
               'SV_ShadingRate', 'SV_ViewID'}
TY = {'float': 'float', 'int': 'int', 'uint': 'uint', 'half': 'float', 'min16f': 'float', 'min16i': 'int', 'min16u': 'uint',
      'bool': 'uint'}
# Every input at the register and components the pixel shader reads it from: per register, the
# semantics in component order, each widened up to the next one's start (or w); a register whose first
# semantic starts after x gets a pad output first. Declared in register order, dxc's prefix-stable
# packing then gives the same layout.
COMP = 'xyzw'
regs = {}
for f in ins:
    name, idx, mask, reg = f[0], f[1], f[2], f[3]
    if name in SYS_PS_ONLY or mask == 'N/A' or not reg.isdigit():
        continue
    fmt = f[5] if len(f) > 5 else 'float'
    regs.setdefault(int(reg), []).append((COMP.index(mask[0]), name, idx, TY.get(fmt, 'float')))
fields = []
npad = 0
for r in sorted(regs):
    items = sorted(regs[r])
    if items[0][0] > 0:
        ty0 = items[0][3]
        q = 'nointerpolation ' if ty0 != 'float' else ''
        fields.append((ty0 + (str(items[0][0]) if items[0][0] > 1 else ''), 'LARPPAD' + str(npad), q))
        npad += 1
    for k, (c0, name, idx, ty) in enumerate(items):
        end = items[k + 1][0] if k + 1 < len(items) else 4
        n = end - c0
        if name == 'SV_Position':
            fields.append(('float4', 'SV_Position', ''))
            continue
        if name.startswith('SV_ClipDistance') or name.startswith('SV_CullDistance'):
            n = len([x for x in next(f for f in ins if f[0] == name and f[1] == idx)[2]])
        mode = interp.get((name, idx), '')
        q = ''
        if ty != 'float' or 'nointerpolation' in mode or 'constant' in mode:
            q = 'nointerpolation '
        elif 'noperspective' in mode:
            q = 'noperspective '
        if 'centroid' in mode and ty == 'float':
            q += 'centroid '
        if 'sample' in mode and ty == 'float':
            q += 'sample '
        sem = name + (idx if not name.startswith('SV_') or idx != '0' else '')
        fields.append((ty + (str(n) if n > 1 else ''), sem, q))
if not any(x == 'SV_Position' for _, x, _ in fields):
    fields.append(('float4', 'SV_Position', ''))
pos = [x for _, x, _ in fields].index('SV_Position')
body = '\n'.join(f'    {q}{t} v{i} : {s};' for i, (t, s, q) in enumerate(fields))
init = '\n'.join(f'    o.v{i} = ({t})((float)id * 0.25);' for i, (t, s, q) in enumerate(fields) if s != 'SV_Position')
vs = f'''struct O {{
{body}
}};
O main(uint id : SV_VertexID) {{
    O o = (O)0;
    o.v{pos} = float4((float)(id & 1), (float)(id >> 1), 0.5, 1.0);
{init}
    return o;
}}
'''
open(os.path.join(out, 'vs.hlsl'), 'w').write(vs)
rtv = []
for f in outs:
    if f[0] == 'SV_Target':
        reg = int(f[1])
        fmt = f[5] if len(f) > 5 else 'float'
        while len(rtv) <= reg:
            rtv.append('DXGI_FORMAT_R32G32B32A32_FLOAT')
        rtv[reg] = {'uint': 'DXGI_FORMAT_R32G32B32A32_UINT', 'int': 'DXGI_FORMAT_R32G32B32A32_SINT'}.get(TY.get(fmt, 'float'), 'DXGI_FORMAT_R32G32B32A32_FLOAT')
gpso = f'''# schemaVersion
1.0

# InputLayoutNumElements
0

# InputLayout
{{ }}

#PrimitiveTopologyType
D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE

# NumRenderTargets
{len(rtv)}

# RTVFormats
{{ {", ".join(rtv) if rtv else "DXGI_FORMAT_UNKNOWN"} }}
'''
open(os.path.join(out, 'state.gpso'), 'w').write(gpso)
r = subprocess.run([DXC, '-T', 'vs_6_6', '-E', 'main', '-Fo', os.path.join(out, 'vs.dxil'), os.path.join(out, 'vs.hlsl')],
                   capture_output=True, text=True, errors='replace')
if r.returncode != 0:
    sys.stderr.write(r.stderr[:2000])
    sys.exit(3)
