; Ported from larp-frontier (GPL-3.0-or-later), crates/larp-shader/src/emit/join/hdr_join.ll
; Compiled from shaders/hdr/join_probe.hlsl in larp-frontier; RenoDX RenoDRT by clshortfuse (MIT).
define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 0, i32 0, i32 0, i1 false)
  %2 = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 3, i32 0, i32 0, i1 false)
  %3 = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 2, i32 0, i32 13, i1 false)
  %4 = call i32 @dx.op.loadInput.i32(i32 4, i32 5, i32 0, i8 0, i32 undef)
  %5 = call float @dx.op.loadInput.f32(i32 4, i32 4, i32 0, i8 0, i32 undef)
  %6 = call float @dx.op.loadInput.f32(i32 4, i32 4, i32 0, i8 1, i32 undef)
  %7 = call float @dx.op.loadInput.f32(i32 4, i32 3, i32 0, i8 0, i32 undef)
  %8 = call float @dx.op.loadInput.f32(i32 4, i32 3, i32 0, i8 1, i32 undef)
  %9 = call float @dx.op.loadInput.f32(i32 4, i32 3, i32 0, i8 2, i32 undef)
  %10 = call float @dx.op.loadInput.f32(i32 4, i32 2, i32 0, i8 0, i32 undef)
  %11 = call float @dx.op.loadInput.f32(i32 4, i32 2, i32 0, i8 1, i32 undef)
  %12 = call float @dx.op.loadInput.f32(i32 4, i32 2, i32 0, i8 2, i32 undef)
  %13 = call float @dx.op.loadInput.f32(i32 4, i32 1, i32 0, i8 0, i32 undef)
  %14 = call float @dx.op.loadInput.f32(i32 4, i32 1, i32 0, i8 1, i32 undef)
  %15 = call float @dx.op.loadInput.f32(i32 4, i32 1, i32 0, i8 2, i32 undef)
  %16 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 0, i32 undef)
  %17 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 1, i32 undef)
  %18 = icmp ne i32 %4, 0
  %19 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 3)
  %20 = extractvalue %dx.types.CBufRet.f32 %19, 3
  %21 = fcmp fast ogt float %20, 5.000000e-01
  %22 = and i1 %18, %21
  br i1 %22, label %23, label %3893
; <label>:23
  %24 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 0)
  %25 = extractvalue %dx.types.CBufRet.f32 %24, 0
  %26 = call float @dx.op.unary.f32(i32 26, float %25)
  %27 = fptosi float %26 to i32
  %28 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 1)
  %29 = extractvalue %dx.types.CBufRet.f32 %28, 0
  %30 = fadd fast float %29, -1.000000e+00
  %31 = call float @dx.op.unary.f32(i32 6, float %30)
  %32 = fcmp fast ogt float %31, 0x3F50624DE0000000
  br i1 %32, label %70, label %33
; <label>:33
  %34 = extractvalue %dx.types.CBufRet.f32 %28, 1
  %35 = fadd fast float %34, -1.000000e+00
  %36 = call float @dx.op.unary.f32(i32 6, float %35)
  %37 = fcmp fast ogt float %36, 0x3F50624DE0000000
  br i1 %37, label %70, label %38
; <label>:38
  %39 = extractvalue %dx.types.CBufRet.f32 %28, 2
  %40 = fadd fast float %39, -1.000000e+00
  %41 = call float @dx.op.unary.f32(i32 6, float %40)
  %42 = fcmp fast ogt float %41, 0x3F50624DE0000000
  br i1 %42, label %70, label %43
; <label>:43
  %44 = extractvalue %dx.types.CBufRet.f32 %28, 3
  %45 = fadd fast float %44, -1.000000e+00
  %46 = call float @dx.op.unary.f32(i32 6, float %45)
  %47 = fcmp fast ogt float %46, 0x3F50624DE0000000
  br i1 %47, label %70, label %48
; <label>:48
  %49 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %50 = extractvalue %dx.types.CBufRet.f32 %49, 0
  %51 = fadd fast float %50, -1.000000e+00
  %52 = call float @dx.op.unary.f32(i32 6, float %51)
  %53 = fcmp fast ogt float %52, 0x3F50624DE0000000
  br i1 %53, label %70, label %54
; <label>:54
  %55 = extractvalue %dx.types.CBufRet.f32 %49, 1
  %56 = fadd fast float %55, -1.000000e+00
  %57 = call float @dx.op.unary.f32(i32 6, float %56)
  %58 = fcmp fast ogt float %57, 0x3F50624DE0000000
  %59 = extractvalue %dx.types.CBufRet.f32 %49, 2
  %60 = fcmp fast ogt float %59, 0x3F50624DE0000000
  %61 = or i1 %58, %60
  %62 = extractvalue %dx.types.CBufRet.f32 %49, 3
  %63 = fcmp fast ogt float %62, 0x3F50624DE0000000
  %64 = or i1 %61, %63
  br i1 %64, label %70, label %65
; <label>:65
  %66 = extractvalue %dx.types.CBufRet.f32 %24, 2
  %67 = fadd fast float %66, -2.030000e+02
  %68 = call float @dx.op.unary.f32(i32 6, float %67)
  %69 = fcmp fast ogt float %68, 5.000000e-01
  br label %70
; <label>:70
  %71 = phi i1 [ true, %54 ], [ true, %48 ], [ true, %43 ], [ true, %38 ], [ true, %33 ], [ true, %23 ], [ %69, %65 ]
  %72 = icmp ne i32 %27, 0
  %73 = or i1 %72, %71
  br i1 %73, label %74, label %3893
; <label>:74
  %75 = extractvalue %dx.types.CBufRet.f32 %24, 1
  %76 = call float @dx.op.binary.f32(i32 35, float %75, float 1.000000e+02)
  %77 = extractvalue %dx.types.CBufRet.f32 %24, 2
  %78 = call float @dx.op.binary.f32(i32 35, float %77, float 5.000000e+01)
  %79 = call float @dx.op.binary.f32(i32 36, float %78, float %76)
  %80 = fdiv fast float %76, %79
  %81 = call float @dx.op.binary.f32(i32 35, float %80, float 1.000000e+00)
  %82 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %13)
  br i1 %82, label %86, label %83
; <label>:83
  %84 = call float @dx.op.binary.f32(i32 35, float %13, float 0.000000e+00)
  %85 = call float @dx.op.binary.f32(i32 36, float %84, float 6.550400e+04)
  br label %86
; <label>:86
  %87 = phi float [ %85, %83 ], [ 0.000000e+00, %74 ]
  %88 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %14)
  br i1 %88, label %92, label %89
; <label>:89
  %90 = call float @dx.op.binary.f32(i32 35, float %14, float 0.000000e+00)
  %91 = call float @dx.op.binary.f32(i32 36, float %90, float 6.550400e+04)
  br label %92
; <label>:92
  %93 = phi float [ %91, %89 ], [ 0.000000e+00, %86 ]
  %94 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %15)
  br i1 %94, label %98, label %95
; <label>:95
  %96 = call float @dx.op.binary.f32(i32 35, float %15, float 0.000000e+00)
  %97 = call float @dx.op.binary.f32(i32 36, float %96, float 6.550400e+04)
  br label %98
; <label>:98
  %99 = phi float [ %97, %95 ], [ 0.000000e+00, %92 ]
  %100 = fmul fast float %87, 0x3F742D6620000000
  %101 = fmul fast float %93, 0x3F742D6620000000
  %102 = fmul fast float %99, 0x3F742D6620000000
  %103 = icmp eq i32 %27, 0
  br i1 %103, label %104, label %334
; <label>:104
  %105 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %100)
  br i1 %105, label %109, label %106
; <label>:106
  %107 = call float @dx.op.binary.f32(i32 35, float %100, float 0.000000e+00)
  %108 = call float @dx.op.binary.f32(i32 36, float %107, float 6.550400e+04)
  br label %109
; <label>:109
  %110 = phi float [ %108, %106 ], [ 0.000000e+00, %104 ]
  %111 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %101)
  br i1 %111, label %115, label %112
; <label>:112
  %113 = call float @dx.op.binary.f32(i32 35, float %101, float 0.000000e+00)
  %114 = call float @dx.op.binary.f32(i32 36, float %113, float 6.550400e+04)
  br label %115
; <label>:115
  %116 = phi float [ %114, %112 ], [ 0.000000e+00, %109 ]
  %117 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %102)
  br i1 %117, label %121, label %118
; <label>:118
  %119 = call float @dx.op.binary.f32(i32 35, float %102, float 0.000000e+00)
  %120 = call float @dx.op.binary.f32(i32 36, float %119, float 6.550400e+04)
  br label %121
; <label>:121
  %122 = phi float [ %120, %118 ], [ 0.000000e+00, %115 ]
  %123 = call float @dx.op.binary.f32(i32 35, float %29, float 0.000000e+00)
  %124 = fmul fast float %123, %110
  %125 = fmul fast float %123, %116
  %126 = fmul fast float %123, %122
  %127 = call float @dx.op.dot3.f32(i32 55, float %124, float %125, float %126, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %128 = fcmp fast ogt float %127, 0x3EB0C6F7A0000000
  br i1 %128, label %129, label %192
; <label>:129
  %130 = extractvalue %dx.types.CBufRet.f32 %28, 3
  %131 = fadd fast float %130, -1.000000e+00
  %132 = call float @dx.op.unary.f32(i32 6, float %131)
  %133 = fcmp fast ogt float %132, 0x3F50624DE0000000
  br i1 %133, label %134, label %142
; <label>:134
  %135 = call float @dx.op.binary.f32(i32 35, float %130, float 0x3FA99999A0000000)
  %136 = fmul fast float %127, 0x401638E380000000
  %137 = call float @dx.op.binary.f32(i32 35, float %136, float 0x3EB0C6F7A0000000)
  %138 = call float @dx.op.unary.f32(i32 23, float %137)
  %139 = fmul fast float %138, %135
  %140 = call float @dx.op.unary.f32(i32 21, float %139)
  %141 = fmul fast float %140, 0x3FC70A3D80000000
  br label %142
; <label>:142
  %143 = phi float [ %141, %134 ], [ %127, %129 ]
  %144 = extractvalue %dx.types.CBufRet.f32 %28, 1
  %145 = fadd fast float %144, -1.000000e+00
  %146 = call float @dx.op.unary.f32(i32 6, float %145)
  %147 = fcmp fast ogt float %146, 0x3F50624DE0000000
  %148 = fcmp fast ogt float %143, 0x3FC70A3D80000000
  %149 = and i1 %148, %147
  br i1 %149, label %150, label %157
; <label>:150
  %151 = call float @dx.op.binary.f32(i32 35, float %144, float 0x3FA99999A0000000)
  %152 = fmul fast float %143, 0x401638E380000000
  %153 = call float @dx.op.unary.f32(i32 23, float %152)
  %154 = fmul fast float %153, %151
  %155 = call float @dx.op.unary.f32(i32 21, float %154)
  %156 = fmul fast float %155, 0x3FC70A3D80000000
  br label %157
; <label>:157
  %158 = phi float [ %156, %150 ], [ %143, %142 ]
  %159 = extractvalue %dx.types.CBufRet.f32 %28, 2
  %160 = fadd fast float %159, -1.000000e+00
  %161 = call float @dx.op.unary.f32(i32 6, float %160)
  %162 = fcmp fast ogt float %161, 0x3F50624DE0000000
  %163 = fcmp fast olt float %158, 0x3FC70A3D80000000
  %164 = and i1 %163, %162
  br i1 %164, label %165, label %176
; <label>:165
  %166 = fmul fast float %158, 0x401638E380000000
  %167 = call float @dx.op.unary.f32(i32 7, float %166)
  %168 = call float @dx.op.binary.f32(i32 35, float %159, float 0.000000e+00)
  %169 = call float @dx.op.binary.f32(i32 36, float %168, float 2.000000e+00)
  %170 = fsub fast float 1.000000e+00, %169
  %171 = call float @dx.op.unary.f32(i32 21, float %170)
  %172 = call float @dx.op.unary.f32(i32 23, float %167)
  %173 = fmul fast float %172, %171
  %174 = call float @dx.op.unary.f32(i32 21, float %173)
  %175 = fmul fast float %174, 0x3FC70A3D80000000
  br label %176
; <label>:176
  %177 = phi float [ %175, %165 ], [ %158, %157 ]
  %178 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %179 = extractvalue %dx.types.CBufRet.f32 %178, 3
  %180 = fcmp fast ogt float %179, 0x3F50624DE0000000
  br i1 %180, label %181, label %186
; <label>:181
  %182 = fmul fast float %179, 0x3F747AE140000000
  %183 = fadd fast float %182, %177
  %184 = fdiv fast float %177, %183
  %185 = fmul fast float %184, %177
  br label %186
; <label>:186
  %187 = phi float [ %185, %181 ], [ %177, %176 ]
  %188 = fdiv fast float %187, %127
  %189 = fmul fast float %188, %124
  %190 = fmul fast float %188, %125
  %191 = fmul fast float %188, %126
  br label %192
; <label>:192
  %193 = phi float [ %189, %186 ], [ %124, %121 ]
  %194 = phi float [ %190, %186 ], [ %125, %121 ]
  %195 = phi float [ %191, %186 ], [ %126, %121 ]
  %196 = call float @dx.op.dot3.f32(i32 55, float %193, float %194, float %195, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %197 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %198 = extractvalue %dx.types.CBufRet.f32 %197, 0
  %199 = fadd fast float %198, -1.000000e+00
  %200 = call float @dx.op.unary.f32(i32 6, float %199)
  %201 = fcmp fast ogt float %200, 0x3F50624DE0000000
  br i1 %201, label %202, label %229
; <label>:202
  %203 = fcmp fast ugt float %198, 1.000000e+00
  %204 = fsub fast float %193, %196
  %205 = fsub fast float %194, %196
  %206 = fsub fast float %195, %196
  br i1 %203, label %209, label %207
; <label>:207
  %208 = call float @dx.op.binary.f32(i32 35, float %198, float 0.000000e+00)
  br label %218
; <label>:209
  %210 = call float @dx.op.binary.f32(i32 36, float %194, float %195)
  %211 = call float @dx.op.binary.f32(i32 36, float %193, float %210)
  %212 = fadd fast float %211, 0x3EB0C6F7A0000000
  %213 = fcmp fast ogt float %196, %212
  %214 = fsub fast float %196, %211
  %215 = fdiv fast float %196, %214
  %216 = select i1 %213, float %215, float %198
  %217 = call float @dx.op.binary.f32(i32 36, float %198, float %216)
  br label %218
; <label>:218
  %219 = phi float [ %208, %207 ], [ %217, %209 ]
  %220 = fmul float %219, %206
  %221 = fmul float %219, %205
  %222 = fmul float %219, %204
  %223 = fadd fast float %222, %196
  %224 = fadd fast float %221, %196
  %225 = fadd fast float %220, %196
  %226 = call float @dx.op.binary.f32(i32 35, float %223, float 0.000000e+00)
  %227 = call float @dx.op.binary.f32(i32 35, float %224, float 0.000000e+00)
  %228 = call float @dx.op.binary.f32(i32 35, float %225, float 0.000000e+00)
  br label %229
; <label>:229
  %230 = phi float [ %226, %218 ], [ %193, %192 ]
  %231 = phi float [ %227, %218 ], [ %194, %192 ]
  %232 = phi float [ %228, %218 ], [ %195, %192 ]
  %233 = extractvalue %dx.types.CBufRet.f32 %197, 1
  %234 = fadd fast float %233, -1.000000e+00
  %235 = call float @dx.op.unary.f32(i32 6, float %234)
  %236 = fcmp fast ogt float %235, 0x3F50624DE0000000
  %237 = fcmp fast ogt float %196, 0x3FC70A3D80000000
  %238 = and i1 %237, %236
  br i1 %238, label %239, label %277
; <label>:239
  %240 = call float @dx.op.binary.f32(i32 35, float %81, float 1.000000e+00)
  %241 = fadd fast float %240, 0xBFC70A3D80000000
  %242 = fadd fast float %196, 0xBFC70A3D80000000
  %243 = fdiv fast float %242, %241
  %244 = call float @dx.op.unary.f32(i32 7, float %243)
  %245 = fmul fast float %244, 2.000000e+00
  %246 = fsub fast float 3.000000e+00, %245
  %247 = fmul fast float %244, %244
  %248 = fmul fast float %247, %234
  %249 = fmul fast float %248, %246
  %250 = fadd fast float %249, 1.000000e+00
  %251 = fcmp fast ugt float %250, 1.000000e+00
  %252 = fsub fast float %230, %196
  %253 = fsub fast float %231, %196
  %254 = fsub fast float %232, %196
  br i1 %251, label %257, label %255
; <label>:255
  %256 = call float @dx.op.binary.f32(i32 35, float %250, float 0.000000e+00)
  br label %266
; <label>:257
  %258 = call float @dx.op.binary.f32(i32 36, float %231, float %232)
  %259 = call float @dx.op.binary.f32(i32 36, float %230, float %258)
  %260 = fadd fast float %259, 0x3EB0C6F7A0000000
  %261 = fcmp fast ogt float %196, %260
  %262 = fsub fast float %196, %259
  %263 = fdiv fast float %196, %262
  %264 = select i1 %261, float %263, float %250
  %265 = call float @dx.op.binary.f32(i32 36, float %250, float %264)
  br label %266
; <label>:266
  %267 = phi float [ %256, %255 ], [ %265, %257 ]
  %268 = fmul float %267, %254
  %269 = fmul float %267, %253
  %270 = fmul float %267, %252
  %271 = fadd fast float %270, %196
  %272 = fadd fast float %269, %196
  %273 = fadd fast float %268, %196
  %274 = call float @dx.op.binary.f32(i32 35, float %271, float 0.000000e+00)
  %275 = call float @dx.op.binary.f32(i32 35, float %272, float 0.000000e+00)
  %276 = call float @dx.op.binary.f32(i32 35, float %273, float 0.000000e+00)
  br label %277
; <label>:277
  %278 = phi float [ %274, %266 ], [ %230, %229 ]
  %279 = phi float [ %275, %266 ], [ %231, %229 ]
  %280 = phi float [ %276, %266 ], [ %232, %229 ]
  %281 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %278)
  br i1 %281, label %285, label %282
; <label>:282
  %283 = call float @dx.op.binary.f32(i32 35, float %278, float 0.000000e+00)
  %284 = call float @dx.op.binary.f32(i32 36, float %283, float 6.550400e+04)
  br label %285
; <label>:285
  %286 = phi float [ %284, %282 ], [ 0.000000e+00, %277 ]
  %287 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %279)
  br i1 %287, label %291, label %288
; <label>:288
  %289 = call float @dx.op.binary.f32(i32 35, float %279, float 0.000000e+00)
  %290 = call float @dx.op.binary.f32(i32 36, float %289, float 6.550400e+04)
  br label %291
; <label>:291
  %292 = phi float [ %290, %288 ], [ 0.000000e+00, %285 ]
  %293 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %280)
  br i1 %293, label %297, label %294
; <label>:294
  %295 = call float @dx.op.binary.f32(i32 35, float %280, float 0.000000e+00)
  %296 = call float @dx.op.binary.f32(i32 36, float %295, float 6.550400e+04)
  br label %297
; <label>:297
  %298 = phi float [ %296, %294 ], [ 0.000000e+00, %291 ]
  %299 = extractvalue %dx.types.CBufRet.f32 %197, 2
  %300 = fcmp fast ogt float %299, 0x3F50624DE0000000
  br i1 %300, label %301, label %321
; <label>:301
  %302 = call float @dx.op.dot3.f32(i32 55, float %286, float %292, float %298, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %303 = call float @dx.op.binary.f32(i32 35, float %302, float 0.000000e+00)
  %304 = fadd fast float %303, 0xBFC70A3D80000000
  %305 = fadd fast float %81, 0xBFC70A3D80000000
  %306 = call float @dx.op.binary.f32(i32 35, float %305, float 0x3FB99999A0000000)
  %307 = fdiv fast float %304, %306
  %308 = call float @dx.op.unary.f32(i32 7, float %307)
  %309 = fmul fast float %308, %308
  %310 = fmul fast float %309, %299
  %311 = call float @dx.op.unary.f32(i32 7, float %310)
  %312 = fsub fast float %303, %286
  %313 = fsub fast float %303, %292
  %314 = fsub fast float %303, %298
  %315 = fmul fast float %311, %312
  %316 = fmul fast float %311, %313
  %317 = fmul fast float %311, %314
  %318 = fadd fast float %315, %286
  %319 = fadd fast float %316, %292
  %320 = fadd fast float %317, %298
  br label %321
; <label>:321
  %322 = phi float [ %318, %301 ], [ %286, %297 ]
  %323 = phi float [ %319, %301 ], [ %292, %297 ]
  %324 = phi float [ %320, %301 ], [ %298, %297 ]
  %325 = call float @dx.op.binary.f32(i32 35, float %322, float 0.000000e+00)
  %326 = call float @dx.op.binary.f32(i32 35, float %323, float 0.000000e+00)
  %327 = call float @dx.op.binary.f32(i32 35, float %324, float 0.000000e+00)
  %328 = call float @dx.op.binary.f32(i32 36, float %325, float %81)
  %329 = call float @dx.op.binary.f32(i32 36, float %326, float %81)
  %330 = call float @dx.op.binary.f32(i32 36, float %327, float %81)
  %331 = fmul fast float %328, %79
  %332 = fmul fast float %329, %79
  %333 = fmul fast float %330, %79
  br label %3893
; <label>:334
  %335 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %10)
  br i1 %335, label %339, label %336
; <label>:336
  %337 = call float @dx.op.binary.f32(i32 35, float %10, float 0.000000e+00)
  %338 = call float @dx.op.binary.f32(i32 36, float %337, float 6.550400e+04)
  br label %339
; <label>:339
  %340 = phi float [ %338, %336 ], [ 0.000000e+00, %334 ]
  %341 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %11)
  br i1 %341, label %345, label %342
; <label>:342
  %343 = call float @dx.op.binary.f32(i32 35, float %11, float 0.000000e+00)
  %344 = call float @dx.op.binary.f32(i32 36, float %343, float 6.550400e+04)
  br label %345
; <label>:345
  %346 = phi float [ %344, %342 ], [ 0.000000e+00, %339 ]
  %347 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %12)
  br i1 %347, label %351, label %348
; <label>:348
  %349 = call float @dx.op.binary.f32(i32 35, float %12, float 0.000000e+00)
  %350 = call float @dx.op.binary.f32(i32 36, float %349, float 6.550400e+04)
  br label %351
; <label>:351
  %352 = phi float [ %350, %348 ], [ 0.000000e+00, %345 ]
  %353 = call float @dx.op.unary.f32(i32 21, float %7)
  %354 = fmul fast float %353, 0x3FC70A3D80000000
  %355 = call float @dx.op.unary.f32(i32 21, float %8)
  %356 = fmul fast float %355, 0x3FC70A3D80000000
  %357 = call float @dx.op.unary.f32(i32 21, float %9)
  %358 = fmul fast float %357, 0x3FC70A3D80000000
  %359 = fadd fast float %354, 0xBF696FC420000000
  %360 = fadd fast float %356, 0xBF696FC420000000
  %361 = fadd fast float %358, 0xBF696FC420000000
  %362 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %359)
  br i1 %362, label %366, label %363
; <label>:363
  %364 = call float @dx.op.binary.f32(i32 35, float %359, float 0.000000e+00)
  %365 = call float @dx.op.binary.f32(i32 36, float %364, float 6.550400e+04)
  br label %366
; <label>:366
  %367 = phi float [ %365, %363 ], [ 0.000000e+00, %351 ]
  %368 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %360)
  br i1 %368, label %372, label %369
; <label>:369
  %370 = call float @dx.op.binary.f32(i32 35, float %360, float 0.000000e+00)
  %371 = call float @dx.op.binary.f32(i32 36, float %370, float 6.550400e+04)
  br label %372
; <label>:372
  %373 = phi float [ %371, %369 ], [ 0.000000e+00, %366 ]
  %374 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %361)
  br i1 %374, label %378, label %375
; <label>:375
  %376 = call float @dx.op.binary.f32(i32 35, float %361, float 0.000000e+00)
  %377 = call float @dx.op.binary.f32(i32 36, float %376, float 6.550400e+04)
  br label %378
; <label>:378
  %379 = phi float [ %377, %375 ], [ 0.000000e+00, %372 ]
  %380 = call float @dx.op.dot3.f32(i32 55, float %340, float %346, float %352, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %381 = call float @dx.op.dot3.f32(i32 55, float %367, float %373, float %379, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %382 = call float @dx.op.dot3.f32(i32 55, float %100, float %101, float %102, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %383 = fcmp fast ogt float %380, 1.600000e+01
  %384 = fcmp fast ogt float %380, %381
  %385 = and i1 %383, %384
  br i1 %385, label %386, label %397
; <label>:386
  %387 = fadd fast float %380, -1.600000e+01
  %388 = fmul fast float %387, 3.125000e-02
  %389 = call float @dx.op.unary.f32(i32 7, float %388)
  %390 = fmul fast float %389, 2.000000e+00
  %391 = fsub fast float 3.000000e+00, %390
  %392 = fsub fast float %380, %381
  %393 = fmul fast float %389, %389
  %394 = fmul fast float %393, %392
  %395 = fmul fast float %394, %391
  %396 = fadd fast float %395, %381
  br label %397
; <label>:397
  %398 = phi float [ %396, %386 ], [ %381, %378 ]
  %399 = call float @dx.op.tertiary.f32(i32 46, float %5, float 0x3FE30AF340000000, float %6)
  %400 = call %dx.types.ResRet.f32 @dx.op.sampleLevel.f32(i32 62, %dx.types.Handle %1, %dx.types.Handle %2, float %399, float %399, float %399, float undef, i32 0, i32 0, i32 0, float 0.000000e+00)
  %401 = extractvalue %dx.types.ResRet.f32 %400, 0
  %402 = extractvalue %dx.types.ResRet.f32 %400, 1
  %403 = extractvalue %dx.types.ResRet.f32 %400, 2
  %404 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %401)
  br i1 %404, label %408, label %405
; <label>:405
  %406 = call float @dx.op.binary.f32(i32 35, float %401, float 0.000000e+00)
  %407 = call float @dx.op.binary.f32(i32 36, float %406, float 6.550400e+04)
  br label %408
; <label>:408
  %409 = phi float [ %407, %405 ], [ 0.000000e+00, %397 ]
  %410 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %402)
  br i1 %410, label %414, label %411
; <label>:411
  %412 = call float @dx.op.binary.f32(i32 35, float %402, float 0.000000e+00)
  %413 = call float @dx.op.binary.f32(i32 36, float %412, float 6.550400e+04)
  br label %414
; <label>:414
  %415 = phi float [ %413, %411 ], [ 0.000000e+00, %408 ]
  %416 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %403)
  br i1 %416, label %420, label %417
; <label>:417
  %418 = call float @dx.op.binary.f32(i32 35, float %403, float 0.000000e+00)
  %419 = call float @dx.op.binary.f32(i32 36, float %418, float 6.550400e+04)
  br label %420
; <label>:420
  %421 = phi float [ %419, %417 ], [ 0.000000e+00, %414 ]
  %422 = call float @dx.op.dot3.f32(i32 55, float %409, float %415, float %421, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %423 = fmul fast float %422, 0x3F742D6620000000
  %424 = call %dx.types.ResRet.f32 @dx.op.sampleLevel.f32(i32 62, %dx.types.Handle %1, %dx.types.Handle %2, float 1.000000e+00, float 1.000000e+00, float 1.000000e+00, float undef, i32 0, i32 0, i32 0, float 0.000000e+00)
  %425 = extractvalue %dx.types.ResRet.f32 %424, 0
  %426 = extractvalue %dx.types.ResRet.f32 %424, 1
  %427 = extractvalue %dx.types.ResRet.f32 %424, 2
  %428 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %425)
  br i1 %428, label %432, label %429
; <label>:429
  %430 = call float @dx.op.binary.f32(i32 35, float %425, float 0.000000e+00)
  %431 = call float @dx.op.binary.f32(i32 36, float %430, float 6.550400e+04)
  br label %432
; <label>:432
  %433 = phi float [ %431, %429 ], [ 0.000000e+00, %420 ]
  %434 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %426)
  br i1 %434, label %438, label %435
; <label>:435
  %436 = call float @dx.op.binary.f32(i32 35, float %426, float 0.000000e+00)
  %437 = call float @dx.op.binary.f32(i32 36, float %436, float 6.550400e+04)
  br label %438
; <label>:438
  %439 = phi float [ %437, %435 ], [ 0.000000e+00, %432 ]
  %440 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %427)
  br i1 %440, label %444, label %441
; <label>:441
  %442 = call float @dx.op.binary.f32(i32 35, float %427, float 0.000000e+00)
  %443 = call float @dx.op.binary.f32(i32 36, float %442, float 6.550400e+04)
  br label %444
; <label>:444
  %445 = phi float [ %443, %441 ], [ 0.000000e+00, %438 ]
  %446 = call float @dx.op.dot3.f32(i32 55, float %433, float %439, float %445, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %447 = fmul fast float %446, 0x3F742D6620000000
  %448 = call float @dx.op.binary.f32(i32 35, float %423, float 0x3FB99999A0000000)
  %449 = call float @dx.op.binary.f32(i32 36, float %448, float 1.500000e+00)
  %450 = fmul fast float %449, %398
  %451 = fmul fast float %446, 0x3F6A3B04C0000000
  %452 = call float @dx.op.binary.f32(i32 35, float %451, float 1.500000e+00)
  %453 = fcmp fast ogt float %447, 1.500000e+00
  %454 = fcmp fast ogt float %382, %452
  %455 = and i1 %453, %454
  %456 = fcmp fast ogt float %450, %382
  %457 = and i1 %456, %455
  br i1 %457, label %458, label %484
; <label>:458
  %459 = call float @dx.op.binary.f32(i32 35, float %447, float 1.000000e+00)
  %460 = fdiv fast float %81, %459
  %461 = fmul fast float %460, 1.500000e+00
  %462 = call float @dx.op.binary.f32(i32 35, float %461, float 4.000000e+00)
  %463 = call float @dx.op.binary.f32(i32 35, float %462, float 4.000000e+00)
  %464 = call float @dx.op.binary.f32(i32 36, float %463, float 1.600000e+01)
  %465 = fmul fast float %446, 0x3F732B2100000000
  %466 = fadd fast float %452, 0x3FC3333340000000
  %467 = call float @dx.op.binary.f32(i32 35, float %465, float %466)
  %468 = fsub fast float %467, %452
  %469 = fsub fast float %382, %452
  %470 = fdiv fast float %469, %468
  %471 = call float @dx.op.unary.f32(i32 7, float %470)
  %472 = fmul fast float %471, 2.000000e+00
  %473 = fsub fast float 3.000000e+00, %472
  %474 = fsub fast float %450, %382
  %475 = fmul fast float %471, %471
  %476 = fmul fast float %475, %474
  %477 = fmul fast float %476, %473
  %478 = fadd fast float %477, %382
  %479 = fdiv fast float %478, %382
  %480 = call float @dx.op.binary.f32(i32 36, float %479, float %464)
  %481 = fmul fast float %480, %100
  %482 = fmul fast float %480, %101
  %483 = fmul fast float %480, %102
  br label %484
; <label>:484
  %485 = phi float [ %481, %458 ], [ %100, %444 ]
  %486 = phi float [ %482, %458 ], [ %101, %444 ]
  %487 = phi float [ %483, %458 ], [ %102, %444 ]
  %488 = extractvalue %dx.types.CBufRet.f32 %19, 1
  %489 = call float @dx.op.unary.f32(i32 7, float %488)
  %490 = fsub fast float %485, %340
  %491 = fsub fast float %486, %346
  %492 = fsub fast float %487, %352
  %493 = fmul fast float %489, %490
  %494 = fmul fast float %489, %491
  %495 = fmul fast float %489, %492
  %496 = fadd fast float %493, %340
  %497 = fadd fast float %494, %346
  %498 = fadd fast float %495, %352
  %499 = add i32 %27, -5
  %500 = icmp ugt i32 %499, 1
  br i1 %500, label %501, label %694
; <label>:501
  %502 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %496)
  br i1 %502, label %506, label %503
; <label>:503
  %504 = call float @dx.op.binary.f32(i32 35, float %496, float 0.000000e+00)
  %505 = call float @dx.op.binary.f32(i32 36, float %504, float 6.550400e+04)
  br label %506
; <label>:506
  %507 = phi float [ %505, %503 ], [ 0.000000e+00, %501 ]
  %508 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %497)
  br i1 %508, label %512, label %509
; <label>:509
  %510 = call float @dx.op.binary.f32(i32 35, float %497, float 0.000000e+00)
  %511 = call float @dx.op.binary.f32(i32 36, float %510, float 6.550400e+04)
  br label %512
; <label>:512
  %513 = phi float [ %511, %509 ], [ 0.000000e+00, %506 ]
  %514 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %498)
  br i1 %514, label %518, label %515
; <label>:515
  %516 = call float @dx.op.binary.f32(i32 35, float %498, float 0.000000e+00)
  %517 = call float @dx.op.binary.f32(i32 36, float %516, float 6.550400e+04)
  br label %518
; <label>:518
  %519 = phi float [ %517, %515 ], [ 0.000000e+00, %512 ]
  %520 = call float @dx.op.binary.f32(i32 35, float %29, float 0.000000e+00)
  %521 = fmul fast float %520, %507
  %522 = fmul fast float %520, %513
  %523 = fmul fast float %520, %519
  %524 = call float @dx.op.dot3.f32(i32 55, float %521, float %522, float %523, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %525 = fcmp fast ogt float %524, 0x3EB0C6F7A0000000
  br i1 %525, label %526, label %589
; <label>:526
  %527 = extractvalue %dx.types.CBufRet.f32 %28, 3
  %528 = fadd fast float %527, -1.000000e+00
  %529 = call float @dx.op.unary.f32(i32 6, float %528)
  %530 = fcmp fast ogt float %529, 0x3F50624DE0000000
  br i1 %530, label %531, label %539
; <label>:531
  %532 = call float @dx.op.binary.f32(i32 35, float %527, float 0x3FA99999A0000000)
  %533 = fmul fast float %524, 0x401638E380000000
  %534 = call float @dx.op.binary.f32(i32 35, float %533, float 0x3EB0C6F7A0000000)
  %535 = call float @dx.op.unary.f32(i32 23, float %534)
  %536 = fmul fast float %535, %532
  %537 = call float @dx.op.unary.f32(i32 21, float %536)
  %538 = fmul fast float %537, 0x3FC70A3D80000000
  br label %539
; <label>:539
  %540 = phi float [ %538, %531 ], [ %524, %526 ]
  %541 = extractvalue %dx.types.CBufRet.f32 %28, 1
  %542 = fadd fast float %541, -1.000000e+00
  %543 = call float @dx.op.unary.f32(i32 6, float %542)
  %544 = fcmp fast ogt float %543, 0x3F50624DE0000000
  %545 = fcmp fast ogt float %540, 0x3FC70A3D80000000
  %546 = and i1 %545, %544
  br i1 %546, label %547, label %554
; <label>:547
  %548 = call float @dx.op.binary.f32(i32 35, float %541, float 0x3FA99999A0000000)
  %549 = fmul fast float %540, 0x401638E380000000
  %550 = call float @dx.op.unary.f32(i32 23, float %549)
  %551 = fmul fast float %550, %548
  %552 = call float @dx.op.unary.f32(i32 21, float %551)
  %553 = fmul fast float %552, 0x3FC70A3D80000000
  br label %554
; <label>:554
  %555 = phi float [ %553, %547 ], [ %540, %539 ]
  %556 = extractvalue %dx.types.CBufRet.f32 %28, 2
  %557 = fadd fast float %556, -1.000000e+00
  %558 = call float @dx.op.unary.f32(i32 6, float %557)
  %559 = fcmp fast ogt float %558, 0x3F50624DE0000000
  %560 = fcmp fast olt float %555, 0x3FC70A3D80000000
  %561 = and i1 %560, %559
  br i1 %561, label %562, label %573
; <label>:562
  %563 = fmul fast float %555, 0x401638E380000000
  %564 = call float @dx.op.unary.f32(i32 7, float %563)
  %565 = call float @dx.op.binary.f32(i32 35, float %556, float 0.000000e+00)
  %566 = call float @dx.op.binary.f32(i32 36, float %565, float 2.000000e+00)
  %567 = fsub fast float 1.000000e+00, %566
  %568 = call float @dx.op.unary.f32(i32 21, float %567)
  %569 = call float @dx.op.unary.f32(i32 23, float %564)
  %570 = fmul fast float %569, %568
  %571 = call float @dx.op.unary.f32(i32 21, float %570)
  %572 = fmul fast float %571, 0x3FC70A3D80000000
  br label %573
; <label>:573
  %574 = phi float [ %572, %562 ], [ %555, %554 ]
  %575 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %576 = extractvalue %dx.types.CBufRet.f32 %575, 3
  %577 = fcmp fast ogt float %576, 0x3F50624DE0000000
  br i1 %577, label %578, label %583
; <label>:578
  %579 = fmul fast float %576, 0x3F747AE140000000
  %580 = fadd fast float %579, %574
  %581 = fdiv fast float %574, %580
  %582 = fmul fast float %581, %574
  br label %583
; <label>:583
  %584 = phi float [ %582, %578 ], [ %574, %573 ]
  %585 = fdiv fast float %584, %524
  %586 = fmul fast float %585, %521
  %587 = fmul fast float %585, %522
  %588 = fmul fast float %585, %523
  br label %589
; <label>:589
  %590 = phi float [ %586, %583 ], [ %521, %518 ]
  %591 = phi float [ %587, %583 ], [ %522, %518 ]
  %592 = phi float [ %588, %583 ], [ %523, %518 ]
  %593 = call float @dx.op.dot3.f32(i32 55, float %590, float %591, float %592, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %594 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %595 = extractvalue %dx.types.CBufRet.f32 %594, 0
  %596 = fadd fast float %595, -1.000000e+00
  %597 = call float @dx.op.unary.f32(i32 6, float %596)
  %598 = fcmp fast ogt float %597, 0x3F50624DE0000000
  br i1 %598, label %599, label %626
; <label>:599
  %600 = fcmp fast ugt float %595, 1.000000e+00
  %601 = fsub fast float %590, %593
  %602 = fsub fast float %591, %593
  %603 = fsub fast float %592, %593
  br i1 %600, label %606, label %604
; <label>:604
  %605 = call float @dx.op.binary.f32(i32 35, float %595, float 0.000000e+00)
  br label %615
; <label>:606
  %607 = call float @dx.op.binary.f32(i32 36, float %591, float %592)
  %608 = call float @dx.op.binary.f32(i32 36, float %590, float %607)
  %609 = fadd fast float %608, 0x3EB0C6F7A0000000
  %610 = fcmp fast ogt float %593, %609
  %611 = fsub fast float %593, %608
  %612 = fdiv fast float %593, %611
  %613 = select i1 %610, float %612, float %595
  %614 = call float @dx.op.binary.f32(i32 36, float %595, float %613)
  br label %615
; <label>:615
  %616 = phi float [ %605, %604 ], [ %614, %606 ]
  %617 = fmul float %616, %603
  %618 = fmul float %616, %602
  %619 = fmul float %616, %601
  %620 = fadd fast float %619, %593
  %621 = fadd fast float %618, %593
  %622 = fadd fast float %617, %593
  %623 = call float @dx.op.binary.f32(i32 35, float %620, float 0.000000e+00)
  %624 = call float @dx.op.binary.f32(i32 35, float %621, float 0.000000e+00)
  %625 = call float @dx.op.binary.f32(i32 35, float %622, float 0.000000e+00)
  br label %626
; <label>:626
  %627 = phi float [ %623, %615 ], [ %590, %589 ]
  %628 = phi float [ %624, %615 ], [ %591, %589 ]
  %629 = phi float [ %625, %615 ], [ %592, %589 ]
  %630 = extractvalue %dx.types.CBufRet.f32 %594, 1
  %631 = fadd fast float %630, -1.000000e+00
  %632 = call float @dx.op.unary.f32(i32 6, float %631)
  %633 = fcmp fast ogt float %632, 0x3F50624DE0000000
  %634 = fcmp fast ogt float %593, 0x3FC70A3D80000000
  %635 = and i1 %634, %633
  br i1 %635, label %636, label %674
; <label>:636
  %637 = call float @dx.op.binary.f32(i32 35, float %81, float 1.000000e+00)
  %638 = fadd fast float %637, 0xBFC70A3D80000000
  %639 = fadd fast float %593, 0xBFC70A3D80000000
  %640 = fdiv fast float %639, %638
  %641 = call float @dx.op.unary.f32(i32 7, float %640)
  %642 = fmul fast float %641, 2.000000e+00
  %643 = fsub fast float 3.000000e+00, %642
  %644 = fmul fast float %641, %641
  %645 = fmul fast float %644, %631
  %646 = fmul fast float %645, %643
  %647 = fadd fast float %646, 1.000000e+00
  %648 = fcmp fast ugt float %647, 1.000000e+00
  %649 = fsub fast float %627, %593
  %650 = fsub fast float %628, %593
  %651 = fsub fast float %629, %593
  br i1 %648, label %654, label %652
; <label>:652
  %653 = call float @dx.op.binary.f32(i32 35, float %647, float 0.000000e+00)
  br label %663
; <label>:654
  %655 = call float @dx.op.binary.f32(i32 36, float %628, float %629)
  %656 = call float @dx.op.binary.f32(i32 36, float %627, float %655)
  %657 = fadd fast float %656, 0x3EB0C6F7A0000000
  %658 = fcmp fast ogt float %593, %657
  %659 = fsub fast float %593, %656
  %660 = fdiv fast float %593, %659
  %661 = select i1 %658, float %660, float %647
  %662 = call float @dx.op.binary.f32(i32 36, float %647, float %661)
  br label %663
; <label>:663
  %664 = phi float [ %653, %652 ], [ %662, %654 ]
  %665 = fmul float %664, %651
  %666 = fmul float %664, %650
  %667 = fmul float %664, %649
  %668 = fadd fast float %667, %593
  %669 = fadd fast float %666, %593
  %670 = fadd fast float %665, %593
  %671 = call float @dx.op.binary.f32(i32 35, float %668, float 0.000000e+00)
  %672 = call float @dx.op.binary.f32(i32 35, float %669, float 0.000000e+00)
  %673 = call float @dx.op.binary.f32(i32 35, float %670, float 0.000000e+00)
  br label %674
; <label>:674
  %675 = phi float [ %671, %663 ], [ %627, %626 ]
  %676 = phi float [ %672, %663 ], [ %628, %626 ]
  %677 = phi float [ %673, %663 ], [ %629, %626 ]
  %678 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %675)
  br i1 %678, label %682, label %679
; <label>:679
  %680 = call float @dx.op.binary.f32(i32 35, float %675, float 0.000000e+00)
  %681 = call float @dx.op.binary.f32(i32 36, float %680, float 6.550400e+04)
  br label %682
; <label>:682
  %683 = phi float [ %681, %679 ], [ 0.000000e+00, %674 ]
  %684 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %676)
  br i1 %684, label %688, label %685
; <label>:685
  %686 = call float @dx.op.binary.f32(i32 35, float %676, float 0.000000e+00)
  %687 = call float @dx.op.binary.f32(i32 36, float %686, float 6.550400e+04)
  br label %688
; <label>:688
  %689 = phi float [ %687, %685 ], [ 0.000000e+00, %682 ]
  %690 = call i1 @dx.op.isSpecialFloat.f32(i32 8, float %677)
  br i1 %690, label %694, label %691
; <label>:691
  %692 = call float @dx.op.binary.f32(i32 35, float %677, float 0.000000e+00)
  %693 = call float @dx.op.binary.f32(i32 36, float %692, float 6.550400e+04)
  br label %694
; <label>:694
  %695 = phi float [ %496, %484 ], [ %683, %691 ], [ %683, %688 ]
  %696 = phi float [ %497, %484 ], [ %689, %691 ], [ %689, %688 ]
  %697 = phi float [ %498, %484 ], [ %693, %691 ], [ 0.000000e+00, %688 ]
  %698 = icmp eq i32 %27, 1
  br i1 %698, label %699, label %887
; <label>:699
  %700 = extractvalue %dx.types.CBufRet.f32 %19, 0
  %701 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %702 = extractvalue %dx.types.CBufRet.f32 %701, 2
  %703 = call float @dx.op.dot3.f32(i32 55, float %695, float %696, float %697, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %704 = call float @dx.op.binary.f32(i32 35, float %703, float 0.000000e+00)
  %705 = call float @dx.op.binary.f32(i32 35, float %704, float 0.000000e+00)
  %706 = fmul fast float %81, 0x3FE4CCCCC0000000
  %707 = fcmp fast ugt float %705, %706
  br i1 %707, label %708, label %727
; <label>:708
  %709 = fmul fast float %81, 0x3FD6666680000000
  %710 = call float @dx.op.binary.f32(i32 35, float %709, float 0x3F1A36E2E0000000)
  %711 = fmul fast float %81, 2.500000e+00
  %712 = call float @dx.op.binary.f32(i32 35, float 1.000000e+01, float %711)
  %713 = fsub fast float %705, %706
  %714 = fdiv fast float %713, %710
  %715 = fsub fast float %712, %706
  %716 = fdiv fast float %715, %710
  %717 = call float @dx.op.binary.f32(i32 35, float %716, float 1.500000e+00)
  %718 = fmul fast float %717, %717
  %719 = fdiv fast float %714, %718
  %720 = fadd fast float %719, 1.000000e+00
  %721 = fmul fast float %720, %714
  %722 = fadd fast float %714, 1.000000e+00
  %723 = fdiv fast float %721, %722
  %724 = call float @dx.op.binary.f32(i32 36, float %723, float 1.000000e+00)
  %725 = fmul fast float %724, %710
  %726 = fadd fast float %725, %706
  br label %727
; <label>:727
  %728 = phi float [ %726, %708 ], [ %705, %699 ]
  %729 = fcmp fast ogt float %704, 0x3EB0C6F7A0000000
  br i1 %729, label %730, label %735
; <label>:730
  %731 = fdiv fast float %728, %704
  %732 = fmul fast float %731, %695
  %733 = fmul fast float %731, %696
  %734 = fmul fast float %731, %697
  br label %735
; <label>:735
  %736 = phi float [ %732, %730 ], [ 0.000000e+00, %727 ]
  %737 = phi float [ %733, %730 ], [ 0.000000e+00, %727 ]
  %738 = phi float [ %734, %730 ], [ 0.000000e+00, %727 ]
  %739 = call float @dx.op.binary.f32(i32 35, float %695, float 0.000000e+00)
  %740 = fcmp fast ugt float %739, %706
  br i1 %740, label %741, label %760
; <label>:741
  %742 = fmul fast float %81, 0x3FD6666680000000
  %743 = call float @dx.op.binary.f32(i32 35, float %742, float 0x3F1A36E2E0000000)
  %744 = fmul fast float %81, 2.500000e+00
  %745 = call float @dx.op.binary.f32(i32 35, float 1.000000e+01, float %744)
  %746 = fsub fast float %739, %706
  %747 = fdiv fast float %746, %743
  %748 = fsub fast float %745, %706
  %749 = fdiv fast float %748, %743
  %750 = call float @dx.op.binary.f32(i32 35, float %749, float 1.500000e+00)
  %751 = fmul fast float %750, %750
  %752 = fdiv fast float %747, %751
  %753 = fadd fast float %752, 1.000000e+00
  %754 = fmul fast float %753, %747
  %755 = fadd fast float %747, 1.000000e+00
  %756 = fdiv fast float %754, %755
  %757 = call float @dx.op.binary.f32(i32 36, float %756, float 1.000000e+00)
  %758 = fmul fast float %757, %743
  %759 = fadd fast float %758, %706
  br label %760
; <label>:760
  %761 = phi float [ %759, %741 ], [ %739, %735 ]
  %762 = call float @dx.op.binary.f32(i32 35, float %696, float 0.000000e+00)
  %763 = fcmp fast ugt float %762, %706
  br i1 %763, label %764, label %783
; <label>:764
  %765 = fmul fast float %81, 0x3FD6666680000000
  %766 = call float @dx.op.binary.f32(i32 35, float %765, float 0x3F1A36E2E0000000)
  %767 = fmul fast float %81, 2.500000e+00
  %768 = call float @dx.op.binary.f32(i32 35, float 1.000000e+01, float %767)
  %769 = fsub fast float %762, %706
  %770 = fdiv fast float %769, %766
  %771 = fsub fast float %768, %706
  %772 = fdiv fast float %771, %766
  %773 = call float @dx.op.binary.f32(i32 35, float %772, float 1.500000e+00)
  %774 = fmul fast float %773, %773
  %775 = fdiv fast float %770, %774
  %776 = fadd fast float %775, 1.000000e+00
  %777 = fmul fast float %776, %770
  %778 = fadd fast float %770, 1.000000e+00
  %779 = fdiv fast float %777, %778
  %780 = call float @dx.op.binary.f32(i32 36, float %779, float 1.000000e+00)
  %781 = fmul fast float %780, %766
  %782 = fadd fast float %781, %706
  br label %783
; <label>:783
  %784 = phi float [ %782, %764 ], [ %762, %760 ]
  %785 = call float @dx.op.binary.f32(i32 35, float %697, float 0.000000e+00)
  %786 = fcmp fast ugt float %785, %706
  br i1 %786, label %787, label %806
; <label>:787
  %788 = fmul fast float %81, 0x3FD6666680000000
  %789 = call float @dx.op.binary.f32(i32 35, float %788, float 0x3F1A36E2E0000000)
  %790 = fmul fast float %81, 2.500000e+00
  %791 = call float @dx.op.binary.f32(i32 35, float 1.000000e+01, float %790)
  %792 = fsub fast float %785, %706
  %793 = fdiv fast float %792, %789
  %794 = fsub fast float %791, %706
  %795 = fdiv fast float %794, %789
  %796 = call float @dx.op.binary.f32(i32 35, float %795, float 1.500000e+00)
  %797 = fmul fast float %796, %796
  %798 = fdiv fast float %793, %797
  %799 = fadd fast float %798, 1.000000e+00
  %800 = fmul fast float %799, %793
  %801 = fadd fast float %793, 1.000000e+00
  %802 = fdiv fast float %800, %801
  %803 = call float @dx.op.binary.f32(i32 36, float %802, float 1.000000e+00)
  %804 = fmul fast float %803, %789
  %805 = fadd fast float %804, %706
  br label %806
; <label>:806
  %807 = phi float [ %805, %787 ], [ %785, %783 ]
  %808 = call float @dx.op.binary.f32(i32 35, float %737, float %738)
  %809 = call float @dx.op.binary.f32(i32 35, float %736, float %808)
  %810 = fcmp fast ogt float %809, %81
  %811 = fadd fast float %728, 0x3EB0C6F7A0000000
  %812 = fcmp fast ogt float %809, %811
  %813 = and i1 %810, %812
  br i1 %813, label %814, label %828
; <label>:814
  %815 = fsub fast float %81, %728
  %816 = fsub fast float %809, %728
  %817 = fdiv fast float %815, %816
  %818 = call float @dx.op.unary.f32(i32 7, float %817)
  %819 = fsub fast float %736, %728
  %820 = fsub fast float %737, %728
  %821 = fsub fast float %738, %728
  %822 = fmul fast float %818, %819
  %823 = fmul fast float %818, %820
  %824 = fmul fast float %818, %821
  %825 = fadd fast float %822, %728
  %826 = fadd fast float %823, %728
  %827 = fadd fast float %824, %728
  br label %828
; <label>:828
  %829 = phi float [ %825, %814 ], [ %736, %806 ]
  %830 = phi float [ %826, %814 ], [ %737, %806 ]
  %831 = phi float [ %827, %814 ], [ %738, %806 ]
  %832 = call float @dx.op.binary.f32(i32 35, float %829, float 0.000000e+00)
  %833 = call float @dx.op.binary.f32(i32 35, float %830, float 0.000000e+00)
  %834 = call float @dx.op.binary.f32(i32 35, float %831, float 0.000000e+00)
  %835 = call float @dx.op.binary.f32(i32 36, float %832, float %81)
  %836 = call float @dx.op.binary.f32(i32 36, float %833, float %81)
  %837 = call float @dx.op.binary.f32(i32 36, float %834, float %81)
  %838 = call float @dx.op.binary.f32(i32 35, float %761, float 0.000000e+00)
  %839 = call float @dx.op.binary.f32(i32 35, float %784, float 0.000000e+00)
  %840 = call float @dx.op.binary.f32(i32 35, float %807, float 0.000000e+00)
  %841 = call float @dx.op.binary.f32(i32 36, float %838, float %81)
  %842 = call float @dx.op.binary.f32(i32 36, float %839, float %81)
  %843 = call float @dx.op.binary.f32(i32 36, float %840, float %81)
  %844 = call float @dx.op.unary.f32(i32 7, float %700)
  %845 = fsub fast float %835, %841
  %846 = fsub fast float %836, %842
  %847 = fsub fast float %837, %843
  %848 = fmul fast float %844, %845
  %849 = fmul fast float %844, %846
  %850 = fmul fast float %844, %847
  %851 = fadd fast float %848, %841
  %852 = fadd fast float %849, %842
  %853 = fadd fast float %850, %843
  %854 = fcmp fast ogt float %702, 0x3F50624DE0000000
  %855 = fcmp fast ogt float %728, 0x3FC70A3D80000000
  %856 = and i1 %854, %855
  br i1 %856, label %857, label %877
; <label>:857
  %858 = call float @dx.op.dot3.f32(i32 55, float %851, float %852, float %853, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %859 = call float @dx.op.binary.f32(i32 35, float %858, float 0.000000e+00)
  %860 = fadd fast float %859, 0xBFC70A3D80000000
  %861 = fadd fast float %81, 0xBFC70A3D80000000
  %862 = call float @dx.op.binary.f32(i32 35, float %861, float 0x3FB99999A0000000)
  %863 = fdiv fast float %860, %862
  %864 = call float @dx.op.unary.f32(i32 7, float %863)
  %865 = fmul fast float %864, %864
  %866 = fmul fast float %865, %702
  %867 = call float @dx.op.unary.f32(i32 7, float %866)
  %868 = fsub fast float %859, %851
  %869 = fsub fast float %859, %852
  %870 = fsub fast float %859, %853
  %871 = fmul fast float %867, %868
  %872 = fmul fast float %867, %869
  %873 = fmul fast float %867, %870
  %874 = fadd fast float %871, %851
  %875 = fadd fast float %872, %852
  %876 = fadd fast float %873, %853
  br label %877
; <label>:877
  %878 = phi float [ %874, %857 ], [ %851, %828 ]
  %879 = phi float [ %875, %857 ], [ %852, %828 ]
  %880 = phi float [ %876, %857 ], [ %853, %828 ]
  %881 = call float @dx.op.binary.f32(i32 35, float %878, float 0.000000e+00)
  %882 = call float @dx.op.binary.f32(i32 35, float %879, float 0.000000e+00)
  %883 = call float @dx.op.binary.f32(i32 35, float %880, float 0.000000e+00)
  %884 = call float @dx.op.binary.f32(i32 36, float %881, float %81)
  %885 = call float @dx.op.binary.f32(i32 36, float %882, float %81)
  %886 = call float @dx.op.binary.f32(i32 36, float %883, float %81)
  br label %3871
; <label>:887
  %888 = icmp eq i32 %27, 2
  br i1 %888, label %889, label %1128
; <label>:889
  %890 = extractvalue %dx.types.CBufRet.f32 %19, 0
  %891 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %892 = extractvalue %dx.types.CBufRet.f32 %891, 2
  %893 = call float @dx.op.dot3.f32(i32 55, float %695, float %696, float %697, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %894 = call float @dx.op.binary.f32(i32 35, float %893, float 0.000000e+00)
  %895 = call float @dx.op.binary.f32(i32 35, float %894, float 0.000000e+00)
  %896 = fcmp fast ugt float %895, 0x3FC70A3D80000000
  br i1 %896, label %904, label %897
; <label>:897
  %898 = fmul fast float %895, 0x401638E380000000
  %899 = call float @dx.op.binary.f32(i32 35, float %898, float 0.000000e+00)
  %900 = call float @dx.op.unary.f32(i32 23, float %899)
  %901 = fmul fast float %900, 0x3FF19999A0000000
  %902 = call float @dx.op.unary.f32(i32 21, float %901)
  %903 = fmul fast float %902, 0x3FC70A3D80000000
  br label %929
; <label>:904
  %905 = fadd fast float %895, 0xBFC70A3D80000000
  %906 = fmul fast float %905, 0x3FF19999A0000000
  %907 = fadd fast float %906, 0x3FC70A3D80000000
  %908 = fmul fast float %81, 0x3FDCCCCCC0000000
  %909 = fcmp fast ugt float %907, %908
  br i1 %909, label %910, label %929
; <label>:910
  %911 = fmul fast float %81, 0x3FE19999A0000000
  %912 = call float @dx.op.binary.f32(i32 35, float %911, float 0x3F1A36E2E0000000)
  %913 = fmul fast float %81, 3.000000e+00
  %914 = call float @dx.op.binary.f32(i32 35, float 1.200000e+01, float %913)
  %915 = fsub fast float %907, %908
  %916 = fdiv fast float %915, %912
  %917 = fsub fast float %914, %908
  %918 = fdiv fast float %917, %912
  %919 = call float @dx.op.binary.f32(i32 35, float %918, float 1.500000e+00)
  %920 = fmul fast float %919, %919
  %921 = fdiv fast float %916, %920
  %922 = fadd fast float %921, 1.000000e+00
  %923 = fmul fast float %922, %916
  %924 = fadd fast float %916, 1.000000e+00
  %925 = fdiv fast float %923, %924
  %926 = call float @dx.op.binary.f32(i32 36, float %925, float 1.000000e+00)
  %927 = fmul fast float %926, %912
  %928 = fadd fast float %927, %908
  br label %929
; <label>:929
  %930 = phi float [ %903, %897 ], [ %928, %910 ], [ %907, %904 ]
  %931 = fcmp fast ogt float %894, 0x3EB0C6F7A0000000
  br i1 %931, label %932, label %937
; <label>:932
  %933 = fdiv fast float %930, %894
  %934 = fmul fast float %933, %695
  %935 = fmul fast float %933, %696
  %936 = fmul fast float %933, %697
  br label %937
; <label>:937
  %938 = phi float [ %934, %932 ], [ 0.000000e+00, %929 ]
  %939 = phi float [ %935, %932 ], [ 0.000000e+00, %929 ]
  %940 = phi float [ %936, %932 ], [ 0.000000e+00, %929 ]
  %941 = call float @dx.op.binary.f32(i32 35, float %695, float 0.000000e+00)
  %942 = fcmp fast ugt float %941, 0x3FC70A3D80000000
  br i1 %942, label %950, label %943
; <label>:943
  %944 = fmul fast float %941, 0x401638E380000000
  %945 = call float @dx.op.binary.f32(i32 35, float %944, float 0.000000e+00)
  %946 = call float @dx.op.unary.f32(i32 23, float %945)
  %947 = fmul fast float %946, 0x3FF19999A0000000
  %948 = call float @dx.op.unary.f32(i32 21, float %947)
  %949 = fmul fast float %948, 0x3FC70A3D80000000
  br label %975
; <label>:950
  %951 = fadd fast float %941, 0xBFC70A3D80000000
  %952 = fmul fast float %951, 0x3FF19999A0000000
  %953 = fadd fast float %952, 0x3FC70A3D80000000
  %954 = fmul fast float %81, 0x3FDCCCCCC0000000
  %955 = fcmp fast ugt float %953, %954
  br i1 %955, label %956, label %975
; <label>:956
  %957 = fmul fast float %81, 0x3FE19999A0000000
  %958 = call float @dx.op.binary.f32(i32 35, float %957, float 0x3F1A36E2E0000000)
  %959 = fmul fast float %81, 3.000000e+00
  %960 = call float @dx.op.binary.f32(i32 35, float 1.200000e+01, float %959)
  %961 = fsub fast float %953, %954
  %962 = fdiv fast float %961, %958
  %963 = fsub fast float %960, %954
  %964 = fdiv fast float %963, %958
  %965 = call float @dx.op.binary.f32(i32 35, float %964, float 1.500000e+00)
  %966 = fmul fast float %965, %965
  %967 = fdiv fast float %962, %966
  %968 = fadd fast float %967, 1.000000e+00
  %969 = fmul fast float %968, %962
  %970 = fadd fast float %962, 1.000000e+00
  %971 = fdiv fast float %969, %970
  %972 = call float @dx.op.binary.f32(i32 36, float %971, float 1.000000e+00)
  %973 = fmul fast float %972, %958
  %974 = fadd fast float %973, %954
  br label %975
; <label>:975
  %976 = phi float [ %949, %943 ], [ %974, %956 ], [ %953, %950 ]
  %977 = call float @dx.op.binary.f32(i32 35, float %696, float 0.000000e+00)
  %978 = fcmp fast ugt float %977, 0x3FC70A3D80000000
  br i1 %978, label %986, label %979
; <label>:979
  %980 = fmul fast float %977, 0x401638E380000000
  %981 = call float @dx.op.binary.f32(i32 35, float %980, float 0.000000e+00)
  %982 = call float @dx.op.unary.f32(i32 23, float %981)
  %983 = fmul fast float %982, 0x3FF19999A0000000
  %984 = call float @dx.op.unary.f32(i32 21, float %983)
  %985 = fmul fast float %984, 0x3FC70A3D80000000
  br label %1011
; <label>:986
  %987 = fadd fast float %977, 0xBFC70A3D80000000
  %988 = fmul fast float %987, 0x3FF19999A0000000
  %989 = fadd fast float %988, 0x3FC70A3D80000000
  %990 = fmul fast float %81, 0x3FDCCCCCC0000000
  %991 = fcmp fast ugt float %989, %990
  br i1 %991, label %992, label %1011
; <label>:992
  %993 = fmul fast float %81, 0x3FE19999A0000000
  %994 = call float @dx.op.binary.f32(i32 35, float %993, float 0x3F1A36E2E0000000)
  %995 = fmul fast float %81, 3.000000e+00
  %996 = call float @dx.op.binary.f32(i32 35, float 1.200000e+01, float %995)
  %997 = fsub fast float %989, %990
  %998 = fdiv fast float %997, %994
  %999 = fsub fast float %996, %990
  %1000 = fdiv fast float %999, %994
  %1001 = call float @dx.op.binary.f32(i32 35, float %1000, float 1.500000e+00)
  %1002 = fmul fast float %1001, %1001
  %1003 = fdiv fast float %998, %1002
  %1004 = fadd fast float %1003, 1.000000e+00
  %1005 = fmul fast float %1004, %998
  %1006 = fadd fast float %998, 1.000000e+00
  %1007 = fdiv fast float %1005, %1006
  %1008 = call float @dx.op.binary.f32(i32 36, float %1007, float 1.000000e+00)
  %1009 = fmul fast float %1008, %994
  %1010 = fadd fast float %1009, %990
  br label %1011
; <label>:1011
  %1012 = phi float [ %985, %979 ], [ %1010, %992 ], [ %989, %986 ]
  %1013 = call float @dx.op.binary.f32(i32 35, float %697, float 0.000000e+00)
  %1014 = fcmp fast ugt float %1013, 0x3FC70A3D80000000
  br i1 %1014, label %1022, label %1015
; <label>:1015
  %1016 = fmul fast float %1013, 0x401638E380000000
  %1017 = call float @dx.op.binary.f32(i32 35, float %1016, float 0.000000e+00)
  %1018 = call float @dx.op.unary.f32(i32 23, float %1017)
  %1019 = fmul fast float %1018, 0x3FF19999A0000000
  %1020 = call float @dx.op.unary.f32(i32 21, float %1019)
  %1021 = fmul fast float %1020, 0x3FC70A3D80000000
  br label %1047
; <label>:1022
  %1023 = fadd fast float %1013, 0xBFC70A3D80000000
  %1024 = fmul fast float %1023, 0x3FF19999A0000000
  %1025 = fadd fast float %1024, 0x3FC70A3D80000000
  %1026 = fmul fast float %81, 0x3FDCCCCCC0000000
  %1027 = fcmp fast ugt float %1025, %1026
  br i1 %1027, label %1028, label %1047
; <label>:1028
  %1029 = fmul fast float %81, 0x3FE19999A0000000
  %1030 = call float @dx.op.binary.f32(i32 35, float %1029, float 0x3F1A36E2E0000000)
  %1031 = fmul fast float %81, 3.000000e+00
  %1032 = call float @dx.op.binary.f32(i32 35, float 1.200000e+01, float %1031)
  %1033 = fsub fast float %1025, %1026
  %1034 = fdiv fast float %1033, %1030
  %1035 = fsub fast float %1032, %1026
  %1036 = fdiv fast float %1035, %1030
  %1037 = call float @dx.op.binary.f32(i32 35, float %1036, float 1.500000e+00)
  %1038 = fmul fast float %1037, %1037
  %1039 = fdiv fast float %1034, %1038
  %1040 = fadd fast float %1039, 1.000000e+00
  %1041 = fmul fast float %1040, %1034
  %1042 = fadd fast float %1034, 1.000000e+00
  %1043 = fdiv fast float %1041, %1042
  %1044 = call float @dx.op.binary.f32(i32 36, float %1043, float 1.000000e+00)
  %1045 = fmul fast float %1044, %1030
  %1046 = fadd fast float %1045, %1026
  br label %1047
; <label>:1047
  %1048 = phi float [ %1021, %1015 ], [ %1046, %1028 ], [ %1025, %1022 ]
  %1049 = call float @dx.op.binary.f32(i32 35, float %939, float %940)
  %1050 = call float @dx.op.binary.f32(i32 35, float %938, float %1049)
  %1051 = fcmp fast ogt float %1050, %81
  %1052 = fadd fast float %930, 0x3EB0C6F7A0000000
  %1053 = fcmp fast ogt float %1050, %1052
  %1054 = and i1 %1051, %1053
  br i1 %1054, label %1055, label %1069
; <label>:1055
  %1056 = fsub fast float %81, %930
  %1057 = fsub fast float %1050, %930
  %1058 = fdiv fast float %1056, %1057
  %1059 = call float @dx.op.unary.f32(i32 7, float %1058)
  %1060 = fsub fast float %938, %930
  %1061 = fsub fast float %939, %930
  %1062 = fsub fast float %940, %930
  %1063 = fmul fast float %1059, %1060
  %1064 = fmul fast float %1059, %1061
  %1065 = fmul fast float %1059, %1062
  %1066 = fadd fast float %1063, %930
  %1067 = fadd fast float %1064, %930
  %1068 = fadd fast float %1065, %930
  br label %1069
; <label>:1069
  %1070 = phi float [ %1066, %1055 ], [ %938, %1047 ]
  %1071 = phi float [ %1067, %1055 ], [ %939, %1047 ]
  %1072 = phi float [ %1068, %1055 ], [ %940, %1047 ]
  %1073 = call float @dx.op.binary.f32(i32 35, float %1070, float 0.000000e+00)
  %1074 = call float @dx.op.binary.f32(i32 35, float %1071, float 0.000000e+00)
  %1075 = call float @dx.op.binary.f32(i32 35, float %1072, float 0.000000e+00)
  %1076 = call float @dx.op.binary.f32(i32 36, float %1073, float %81)
  %1077 = call float @dx.op.binary.f32(i32 36, float %1074, float %81)
  %1078 = call float @dx.op.binary.f32(i32 36, float %1075, float %81)
  %1079 = call float @dx.op.binary.f32(i32 35, float %976, float 0.000000e+00)
  %1080 = call float @dx.op.binary.f32(i32 35, float %1012, float 0.000000e+00)
  %1081 = call float @dx.op.binary.f32(i32 35, float %1048, float 0.000000e+00)
  %1082 = call float @dx.op.binary.f32(i32 36, float %1079, float %81)
  %1083 = call float @dx.op.binary.f32(i32 36, float %1080, float %81)
  %1084 = call float @dx.op.binary.f32(i32 36, float %1081, float %81)
  %1085 = call float @dx.op.unary.f32(i32 7, float %890)
  %1086 = fsub fast float %1076, %1082
  %1087 = fsub fast float %1077, %1083
  %1088 = fsub fast float %1078, %1084
  %1089 = fmul fast float %1085, %1086
  %1090 = fmul fast float %1085, %1087
  %1091 = fmul fast float %1085, %1088
  %1092 = fadd fast float %1089, %1082
  %1093 = fadd fast float %1090, %1083
  %1094 = fadd fast float %1091, %1084
  %1095 = fcmp fast ogt float %892, 0x3F50624DE0000000
  %1096 = fcmp fast ogt float %930, 0x3FC70A3D80000000
  %1097 = and i1 %1095, %1096
  br i1 %1097, label %1098, label %1118
; <label>:1098
  %1099 = call float @dx.op.dot3.f32(i32 55, float %1092, float %1093, float %1094, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %1100 = call float @dx.op.binary.f32(i32 35, float %1099, float 0.000000e+00)
  %1101 = fadd fast float %1100, 0xBFC70A3D80000000
  %1102 = fadd fast float %81, 0xBFC70A3D80000000
  %1103 = call float @dx.op.binary.f32(i32 35, float %1102, float 0x3FB99999A0000000)
  %1104 = fdiv fast float %1101, %1103
  %1105 = call float @dx.op.unary.f32(i32 7, float %1104)
  %1106 = fmul fast float %1105, %1105
  %1107 = fmul fast float %1106, %892
  %1108 = call float @dx.op.unary.f32(i32 7, float %1107)
  %1109 = fsub fast float %1100, %1092
  %1110 = fsub fast float %1100, %1093
  %1111 = fsub fast float %1100, %1094
  %1112 = fmul fast float %1108, %1109
  %1113 = fmul fast float %1108, %1110
  %1114 = fmul fast float %1108, %1111
  %1115 = fadd fast float %1112, %1092
  %1116 = fadd fast float %1113, %1093
  %1117 = fadd fast float %1114, %1094
  br label %1118
; <label>:1118
  %1119 = phi float [ %1115, %1098 ], [ %1092, %1069 ]
  %1120 = phi float [ %1116, %1098 ], [ %1093, %1069 ]
  %1121 = phi float [ %1117, %1098 ], [ %1094, %1069 ]
  %1122 = call float @dx.op.binary.f32(i32 35, float %1119, float 0.000000e+00)
  %1123 = call float @dx.op.binary.f32(i32 35, float %1120, float 0.000000e+00)
  %1124 = call float @dx.op.binary.f32(i32 35, float %1121, float 0.000000e+00)
  %1125 = call float @dx.op.binary.f32(i32 36, float %1122, float %81)
  %1126 = call float @dx.op.binary.f32(i32 36, float %1123, float %81)
  %1127 = call float @dx.op.binary.f32(i32 36, float %1124, float %81)
  br label %3871
; <label>:1128
  %1129 = icmp eq i32 %27, 3
  br i1 %1129, label %1130, label %1282
; <label>:1130
  %1131 = extractvalue %dx.types.CBufRet.f32 %19, 0
  %1132 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %1133 = extractvalue %dx.types.CBufRet.f32 %1132, 2
  %1134 = call float @dx.op.dot3.f32(i32 55, float %695, float %696, float %697, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %1135 = call float @dx.op.binary.f32(i32 35, float %1134, float 0.000000e+00)
  %1136 = call float @dx.op.binary.f32(i32 35, float %1135, float 0.000000e+00)
  %1137 = fmul fast float %81, 5.000000e-01
  %1138 = fcmp fast ugt float %1136, %1137
  br i1 %1138, label %1139, label %1149
; <label>:1139
  %1140 = call float @dx.op.binary.f32(i32 35, float %1137, float 0x3F1A36E2E0000000)
  %1141 = fsub fast float %1136, %1137
  %1142 = fsub fast float -0.000000e+00, %1141
  %1143 = fdiv fast float %1142, %1140
  %1144 = fmul fast float %1143, 0x3FF7154760000000
  %1145 = call float @dx.op.unary.f32(i32 21, float %1144)
  %1146 = fsub fast float 1.000000e+00, %1145
  %1147 = fmul fast float %1146, %1140
  %1148 = fadd fast float %1147, %1137
  br label %1149
; <label>:1149
  %1150 = phi float [ %1148, %1139 ], [ %1136, %1130 ]
  %1151 = fcmp fast ogt float %1135, 0x3EB0C6F7A0000000
  br i1 %1151, label %1152, label %1157
; <label>:1152
  %1153 = fdiv fast float %1150, %1135
  %1154 = fmul fast float %1153, %695
  %1155 = fmul fast float %1153, %696
  %1156 = fmul fast float %1153, %697
  br label %1157
; <label>:1157
  %1158 = phi float [ %1154, %1152 ], [ 0.000000e+00, %1149 ]
  %1159 = phi float [ %1155, %1152 ], [ 0.000000e+00, %1149 ]
  %1160 = phi float [ %1156, %1152 ], [ 0.000000e+00, %1149 ]
  %1161 = call float @dx.op.binary.f32(i32 35, float %695, float 0.000000e+00)
  %1162 = fcmp fast ugt float %1161, %1137
  br i1 %1162, label %1163, label %1173
; <label>:1163
  %1164 = call float @dx.op.binary.f32(i32 35, float %1137, float 0x3F1A36E2E0000000)
  %1165 = fsub fast float %1161, %1137
  %1166 = fsub fast float -0.000000e+00, %1165
  %1167 = fdiv fast float %1166, %1164
  %1168 = fmul fast float %1167, 0x3FF7154760000000
  %1169 = call float @dx.op.unary.f32(i32 21, float %1168)
  %1170 = fsub fast float 1.000000e+00, %1169
  %1171 = fmul fast float %1170, %1164
  %1172 = fadd fast float %1171, %1137
  br label %1173
; <label>:1173
  %1174 = phi float [ %1172, %1163 ], [ %1161, %1157 ]
  %1175 = call float @dx.op.binary.f32(i32 35, float %696, float 0.000000e+00)
  %1176 = fcmp fast ugt float %1175, %1137
  br i1 %1176, label %1177, label %1187
; <label>:1177
  %1178 = call float @dx.op.binary.f32(i32 35, float %1137, float 0x3F1A36E2E0000000)
  %1179 = fsub fast float %1175, %1137
  %1180 = fsub fast float -0.000000e+00, %1179
  %1181 = fdiv fast float %1180, %1178
  %1182 = fmul fast float %1181, 0x3FF7154760000000
  %1183 = call float @dx.op.unary.f32(i32 21, float %1182)
  %1184 = fsub fast float 1.000000e+00, %1183
  %1185 = fmul fast float %1184, %1178
  %1186 = fadd fast float %1185, %1137
  br label %1187
; <label>:1187
  %1188 = phi float [ %1186, %1177 ], [ %1175, %1173 ]
  %1189 = call float @dx.op.binary.f32(i32 35, float %697, float 0.000000e+00)
  %1190 = fcmp fast ugt float %1189, %1137
  br i1 %1190, label %1191, label %1201
; <label>:1191
  %1192 = call float @dx.op.binary.f32(i32 35, float %1137, float 0x3F1A36E2E0000000)
  %1193 = fsub fast float %1189, %1137
  %1194 = fsub fast float -0.000000e+00, %1193
  %1195 = fdiv fast float %1194, %1192
  %1196 = fmul fast float %1195, 0x3FF7154760000000
  %1197 = call float @dx.op.unary.f32(i32 21, float %1196)
  %1198 = fsub fast float 1.000000e+00, %1197
  %1199 = fmul fast float %1198, %1192
  %1200 = fadd fast float %1199, %1137
  br label %1201
; <label>:1201
  %1202 = phi float [ %1200, %1191 ], [ %1189, %1187 ]
  %1203 = call float @dx.op.binary.f32(i32 35, float %1159, float %1160)
  %1204 = call float @dx.op.binary.f32(i32 35, float %1158, float %1203)
  %1205 = fcmp fast ogt float %1204, %81
  %1206 = fadd fast float %1150, 0x3EB0C6F7A0000000
  %1207 = fcmp fast ogt float %1204, %1206
  %1208 = and i1 %1205, %1207
  br i1 %1208, label %1209, label %1223
; <label>:1209
  %1210 = fsub fast float %81, %1150
  %1211 = fsub fast float %1204, %1150
  %1212 = fdiv fast float %1210, %1211
  %1213 = call float @dx.op.unary.f32(i32 7, float %1212)
  %1214 = fsub fast float %1158, %1150
  %1215 = fsub fast float %1159, %1150
  %1216 = fsub fast float %1160, %1150
  %1217 = fmul fast float %1213, %1214
  %1218 = fmul fast float %1213, %1215
  %1219 = fmul fast float %1213, %1216
  %1220 = fadd fast float %1217, %1150
  %1221 = fadd fast float %1218, %1150
  %1222 = fadd fast float %1219, %1150
  br label %1223
; <label>:1223
  %1224 = phi float [ %1220, %1209 ], [ %1158, %1201 ]
  %1225 = phi float [ %1221, %1209 ], [ %1159, %1201 ]
  %1226 = phi float [ %1222, %1209 ], [ %1160, %1201 ]
  %1227 = call float @dx.op.binary.f32(i32 35, float %1224, float 0.000000e+00)
  %1228 = call float @dx.op.binary.f32(i32 35, float %1225, float 0.000000e+00)
  %1229 = call float @dx.op.binary.f32(i32 35, float %1226, float 0.000000e+00)
  %1230 = call float @dx.op.binary.f32(i32 36, float %1227, float %81)
  %1231 = call float @dx.op.binary.f32(i32 36, float %1228, float %81)
  %1232 = call float @dx.op.binary.f32(i32 36, float %1229, float %81)
  %1233 = call float @dx.op.binary.f32(i32 35, float %1174, float 0.000000e+00)
  %1234 = call float @dx.op.binary.f32(i32 35, float %1188, float 0.000000e+00)
  %1235 = call float @dx.op.binary.f32(i32 35, float %1202, float 0.000000e+00)
  %1236 = call float @dx.op.binary.f32(i32 36, float %1233, float %81)
  %1237 = call float @dx.op.binary.f32(i32 36, float %1234, float %81)
  %1238 = call float @dx.op.binary.f32(i32 36, float %1235, float %81)
  %1239 = call float @dx.op.unary.f32(i32 7, float %1131)
  %1240 = fsub fast float %1230, %1236
  %1241 = fsub fast float %1231, %1237
  %1242 = fsub fast float %1232, %1238
  %1243 = fmul fast float %1239, %1240
  %1244 = fmul fast float %1239, %1241
  %1245 = fmul fast float %1239, %1242
  %1246 = fadd fast float %1243, %1236
  %1247 = fadd fast float %1244, %1237
  %1248 = fadd fast float %1245, %1238
  %1249 = fcmp fast ogt float %1133, 0x3F50624DE0000000
  %1250 = fcmp fast ogt float %1150, 0x3FC70A3D80000000
  %1251 = and i1 %1249, %1250
  br i1 %1251, label %1252, label %1272
; <label>:1252
  %1253 = call float @dx.op.dot3.f32(i32 55, float %1246, float %1247, float %1248, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %1254 = call float @dx.op.binary.f32(i32 35, float %1253, float 0.000000e+00)
  %1255 = fadd fast float %1254, 0xBFC70A3D80000000
  %1256 = fadd fast float %81, 0xBFC70A3D80000000
  %1257 = call float @dx.op.binary.f32(i32 35, float %1256, float 0x3FB99999A0000000)
  %1258 = fdiv fast float %1255, %1257
  %1259 = call float @dx.op.unary.f32(i32 7, float %1258)
  %1260 = fmul fast float %1259, %1259
  %1261 = fmul fast float %1260, %1133
  %1262 = call float @dx.op.unary.f32(i32 7, float %1261)
  %1263 = fsub fast float %1254, %1246
  %1264 = fsub fast float %1254, %1247
  %1265 = fsub fast float %1254, %1248
  %1266 = fmul fast float %1262, %1263
  %1267 = fmul fast float %1262, %1264
  %1268 = fmul fast float %1262, %1265
  %1269 = fadd fast float %1266, %1246
  %1270 = fadd fast float %1267, %1247
  %1271 = fadd fast float %1268, %1248
  br label %1272
; <label>:1272
  %1273 = phi float [ %1269, %1252 ], [ %1246, %1223 ]
  %1274 = phi float [ %1270, %1252 ], [ %1247, %1223 ]
  %1275 = phi float [ %1271, %1252 ], [ %1248, %1223 ]
  %1276 = call float @dx.op.binary.f32(i32 35, float %1273, float 0.000000e+00)
  %1277 = call float @dx.op.binary.f32(i32 35, float %1274, float 0.000000e+00)
  %1278 = call float @dx.op.binary.f32(i32 35, float %1275, float 0.000000e+00)
  %1279 = call float @dx.op.binary.f32(i32 36, float %1276, float %81)
  %1280 = call float @dx.op.binary.f32(i32 36, float %1277, float %81)
  %1281 = call float @dx.op.binary.f32(i32 36, float %1278, float %81)
  br label %3871
; <label>:1282
  %1283 = icmp ult i32 %499, 2
  br i1 %1283, label %1284, label %3682
; <label>:1284
  %1285 = fmul fast float %87, 0x3F8133A260000000
  %1286 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE3E5B8A0000000, float %101, float %1285)
  %1287 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB5507420000000, float %102, float %1286)
  %1288 = fmul fast float %87, 0xBF45069C60000000
  %1289 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF240BC80000000, float %101, float %1288)
  %1290 = call float @dx.op.tertiary.f32(i32 46, float 0xBF859A5B60000000, float %102, float %1289)
  %1291 = fmul fast float %87, 0xBF1EFF29A0000000
  %1292 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC0820E20000000, float %101, float %1291)
  %1293 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF2729320000000, float %102, float %1292)
  %1294 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 5)
  %1295 = extractvalue %dx.types.CBufRet.f32 %1294, 3
  %1296 = fcmp fast ogt float %1295, 5.000000e-01
  br i1 %1296, label %1297, label %1822
; <label>:1297
  %1298 = call float @dx.op.binary.f32(i32 35, float %381, float 0x3EB0C6F7A0000000)
  %1299 = fdiv fast float %450, %1298
  %1300 = fmul fast float %1299, %367
  %1301 = fmul fast float %1299, %373
  %1302 = fmul fast float %1299, %379
  %1303 = fmul fast float %1300, 0x3FFB47E380000000
  %1304 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE3E5B8A0000000, float %1301, float %1303)
  %1305 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB5507420000000, float %1302, float %1304)
  %1306 = fmul fast float %1300, 0xBFC0AC3E00000000
  %1307 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF240BC80000000, float %1301, float %1306)
  %1308 = call float @dx.op.tertiary.f32(i32 46, float 0xBF859A5B60000000, float %1302, float %1307)
  %1309 = fmul fast float %1300, 0xBF98945600000000
  %1310 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC0820E20000000, float %1301, float %1309)
  %1311 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF2729320000000, float %1302, float %1310)
  %1312 = call float @dx.op.binary.f32(i32 35, float %447, float 1.000000e+00)
  %1313 = call float @dx.op.dot3.f32(i32 55, float %1305, float %1308, float %1311, float 0x3FCB37C140000000, float 0x3FE6E2A960000000, float 0x3FB27B3220000000)
  %1314 = fmul fast float %1312, %1312
  %1315 = call float @dx.op.unary.f32(i32 24, float %1314)
  %1316 = fadd fast float %1315, %1312
  %1317 = fmul fast float %1316, 5.000000e-01
  %1318 = call float @dx.op.unary.f32(i32 23, float %1312)
  %1319 = fmul fast float %1318, 0x4033441340000000
  %1320 = fadd fast float %1319, 1.280000e+02
  %1321 = fdiv fast float %1320, %1317
  %1322 = fadd fast float %1321, 1.000000e+00
  %1323 = fmul fast float %1322, %1317
  %1324 = fdiv fast float %1320, %1323
  %1325 = call float @dx.op.unary.f32(i32 23, float %1324)
  %1326 = call float @dx.op.unary.f32(i32 21, float %1325)
  %1327 = fdiv fast float %1317, %1326
  %1328 = fdiv fast float 0x3FC70A3D80000000, %1327
  %1329 = call float @dx.op.unary.f32(i32 23, float %1328)
  %1330 = call float @dx.op.unary.f32(i32 21, float %1329)
  %1331 = fmul fast float %1316, -5.000000e-01
  %1332 = fmul fast float %1331, %1330
  %1333 = fadd fast float %1330, -1.000000e+00
  %1334 = fdiv fast float %1332, %1333
  %1335 = fdiv fast float 0x3FC70A3D80000000, %1334
  %1336 = fmul fast float %1335, %1317
  %1337 = fadd fast float %1335, %1321
  %1338 = fmul fast float %1337, %1317
  %1339 = fdiv fast float %1320, %1338
  %1340 = call float @dx.op.unary.f32(i32 23, float %1339)
  %1341 = call float @dx.op.unary.f32(i32 21, float %1340)
  %1342 = fdiv fast float %1317, %1341
  %1343 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1313)
  %1344 = fadd fast float %1336, %1313
  %1345 = fdiv fast float %1343, %1344
  %1346 = call float @dx.op.unary.f32(i32 23, float %1345)
  %1347 = call float @dx.op.unary.f32(i32 21, float %1346)
  %1348 = fmul fast float %1347, %1342
  %1349 = fmul fast float %1348, %1348
  %1350 = fdiv fast float %1349, %1348
  %1351 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1350)
  %1352 = call float @dx.op.binary.f32(i32 35, float %1351, float 0.000000e+00)
  %1353 = call float @dx.op.binary.f32(i32 36, float %1352, float %1312)
  %1354 = fcmp fast ogt float %1313, 0.000000e+00
  %1355 = fdiv fast float %1353, %1313
  %1356 = select i1 %1354, float %1355, float 0.000000e+00
  %1357 = fmul fast float %1356, %1305
  %1358 = fmul fast float %1356, %1308
  %1359 = fmul fast float %1356, %1311
  %1360 = fmul fast float %1357, 0x3FE39E7E80000000
  %1361 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD5BABF40000000, float %1358, float %1360)
  %1362 = call float @dx.op.tertiary.f32(i32 46, float 0x3FA8421EA0000000, float %1359, float %1361)
  %1363 = fmul fast float %1357, 0x3FB1F83740000000
  %1364 = call float @dx.op.tertiary.f32(i32 46, float 0x3FED52C560000000, float %1358, float %1363)
  %1365 = call float @dx.op.tertiary.f32(i32 46, float 0x3F8B8CEE60000000, float %1359, float %1364)
  %1366 = fmul fast float %1357, 0x3F951C4100000000
  %1367 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBC0CC3C0000000, float %1358, float %1366)
  %1368 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEBD58580000000, float %1359, float %1367)
  %1369 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1362)
  %1370 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1365)
  %1371 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1368)
  %1372 = fmul fast float %1369, 0x3FFB47E380000000
  %1373 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE3E5B8A0000000, float %1370, float %1372)
  %1374 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB5507420000000, float %1371, float %1373)
  %1375 = fmul fast float %1369, 0xBFC0AC3E00000000
  %1376 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF240BC80000000, float %1370, float %1375)
  %1377 = call float @dx.op.tertiary.f32(i32 46, float 0xBF859A5B60000000, float %1371, float %1376)
  %1378 = fmul fast float %1369, 0xBF98945600000000
  %1379 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC0820E20000000, float %1370, float %1378)
  %1380 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF2729320000000, float %1371, float %1379)
  %1381 = call float @dx.op.binary.f32(i32 36, float %1374, float %1312)
  %1382 = call float @dx.op.binary.f32(i32 36, float %1377, float %1312)
  %1383 = call float @dx.op.binary.f32(i32 36, float %1380, float %1312)
  %1384 = extractvalue %dx.types.CBufRet.f32 %1294, 0
  %1385 = fcmp fast ogt float %1384, 0.000000e+00
  %1386 = extractvalue %dx.types.CBufRet.f32 %1294, 2
  %1387 = fcmp fast ogt float %1386, 0.000000e+00
  %1388 = or i1 %1385, %1387
  %1389 = extractvalue %dx.types.CBufRet.f32 %1294, 1
  %1390 = fcmp fast ogt float %1389, 0.000000e+00
  %1391 = or i1 %1388, %1390
  br i1 %1391, label %1392, label %1644
; <label>:1392
  %1393 = extractvalue %dx.types.CBufRet.f32 %1294, 1
  %1394 = call float @dx.op.dot3.f32(i32 55, float %1287, float %1290, float %1293, float 0x3FCB37C140000000, float 0x3FE6E2A960000000, float 0x3FB27B3220000000)
  %1395 = fdiv fast float %1394, %1313
  %1396 = fmul fast float %1313, 5.000000e+01
  %1397 = call float @dx.op.unary.f32(i32 7, float %1396)
  %1398 = fsub fast float 1.000000e+00, %1395
  %1399 = fmul fast float %1397, %1398
  %1400 = fadd fast float %1399, %1395
  %1401 = fmul fast float %1400, %1305
  %1402 = fmul fast float %1400, %1308
  %1403 = fmul fast float %1400, %1311
  %1404 = fmul fast float %1287, 0x3FD3600E20000000
  %1405 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE39373E0000000, float %1290, float %1404)
  %1406 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB7218700000000, float %1293, float %1405)
  %1407 = fmul fast float %1287, 0x3FC4BF3BC0000000
  %1408 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE6D85BC0000000, float %1290, float %1407)
  %1409 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBFAB49E0000000, float %1293, float %1408)
  %1410 = fmul fast float %1287, 0x3FA41D4100000000
  %1411 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC1EE7100000000, float %1290, float %1410)
  %1412 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE9FDD780000000, float %1293, float %1411)
  %1413 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1406)
  %1414 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1409)
  %1415 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1412)
  %1416 = fmul fast float %1413, 0x3F847AE140000000
  %1417 = fmul fast float %1414, 0x3F847AE140000000
  %1418 = fmul fast float %1415, 0x3F847AE140000000
  %1419 = call float @dx.op.unary.f32(i32 23, float %1416)
  %1420 = call float @dx.op.unary.f32(i32 23, float %1417)
  %1421 = call float @dx.op.unary.f32(i32 23, float %1418)
  %1422 = fmul fast float %1419, 0x3FC4640000000000
  %1423 = fmul fast float %1420, 0x3FC4640000000000
  %1424 = fmul fast float %1421, 0x3FC4640000000000
  %1425 = call float @dx.op.unary.f32(i32 21, float %1422)
  %1426 = call float @dx.op.unary.f32(i32 21, float %1423)
  %1427 = call float @dx.op.unary.f32(i32 21, float %1424)
  %1428 = fmul fast float %1425, 0x4032DA0000000000
  %1429 = fmul fast float %1426, 0x4032DA0000000000
  %1430 = fmul fast float %1427, 0x4032DA0000000000
  %1431 = fadd fast float %1428, 8.359375e-01
  %1432 = fadd fast float %1429, 8.359375e-01
  %1433 = fadd fast float %1430, 8.359375e-01
  %1434 = fmul fast float %1425, 1.868750e+01
  %1435 = fmul fast float %1426, 1.868750e+01
  %1436 = fmul fast float %1427, 1.868750e+01
  %1437 = fadd fast float %1434, 1.000000e+00
  %1438 = fadd fast float %1435, 1.000000e+00
  %1439 = fadd fast float %1436, 1.000000e+00
  %1440 = fdiv fast float %1431, %1437
  %1441 = fdiv fast float %1432, %1438
  %1442 = fdiv fast float %1433, %1439
  %1443 = call float @dx.op.unary.f32(i32 23, float %1440)
  %1444 = call float @dx.op.unary.f32(i32 23, float %1441)
  %1445 = call float @dx.op.unary.f32(i32 23, float %1442)
  %1446 = fmul fast float %1443, 7.884375e+01
  %1447 = fmul fast float %1444, 7.884375e+01
  %1448 = fmul fast float %1445, 7.884375e+01
  %1449 = call float @dx.op.unary.f32(i32 21, float %1446)
  %1450 = call float @dx.op.unary.f32(i32 21, float %1447)
  %1451 = call float @dx.op.unary.f32(i32 21, float %1448)
  %1452 = fmul fast float %1449, 5.000000e-01
  %1453 = call float @dx.op.tertiary.f32(i32 46, float 5.000000e-01, float %1450, float %1452)
  %1454 = fmul fast float %1449, 0x3FF9D1B6E0000000
  %1455 = call float @dx.op.tertiary.f32(i32 46, float 0xC00A965080000000, float %1450, float %1454)
  %1456 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFB5AEA60000000, float %1451, float %1455)
  %1457 = fmul fast float %1449, 0x40118322E0000000
  %1458 = call float @dx.op.tertiary.f32(i32 46, float 0xC010FB6EE0000000, float %1450, float %1457)
  %1459 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC0F68000000000, float %1451, float %1458)
  %1460 = fmul fast float %1401, 0x3FD3600E20000000
  %1461 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE39373E0000000, float %1402, float %1460)
  %1462 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB7218700000000, float %1403, float %1461)
  %1463 = fmul fast float %1401, 0x3FC4BF3BC0000000
  %1464 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE6D85BC0000000, float %1402, float %1463)
  %1465 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBFAB49E0000000, float %1403, float %1464)
  %1466 = fmul fast float %1401, 0x3FA41D4100000000
  %1467 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC1EE7100000000, float %1402, float %1466)
  %1468 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE9FDD780000000, float %1403, float %1467)
  %1469 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1462)
  %1470 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1465)
  %1471 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1468)
  %1472 = fmul fast float %1469, 0x3F847AE140000000
  %1473 = fmul fast float %1470, 0x3F847AE140000000
  %1474 = fmul fast float %1471, 0x3F847AE140000000
  %1475 = call float @dx.op.unary.f32(i32 23, float %1472)
  %1476 = call float @dx.op.unary.f32(i32 23, float %1473)
  %1477 = call float @dx.op.unary.f32(i32 23, float %1474)
  %1478 = fmul fast float %1475, 0x3FC4640000000000
  %1479 = fmul fast float %1476, 0x3FC4640000000000
  %1480 = fmul fast float %1477, 0x3FC4640000000000
  %1481 = call float @dx.op.unary.f32(i32 21, float %1478)
  %1482 = call float @dx.op.unary.f32(i32 21, float %1479)
  %1483 = call float @dx.op.unary.f32(i32 21, float %1480)
  %1484 = fmul fast float %1481, 0x4032DA0000000000
  %1485 = fmul fast float %1482, 0x4032DA0000000000
  %1486 = fmul fast float %1483, 0x4032DA0000000000
  %1487 = fadd fast float %1484, 8.359375e-01
  %1488 = fadd fast float %1485, 8.359375e-01
  %1489 = fadd fast float %1486, 8.359375e-01
  %1490 = fmul fast float %1481, 1.868750e+01
  %1491 = fmul fast float %1482, 1.868750e+01
  %1492 = fmul fast float %1483, 1.868750e+01
  %1493 = fadd fast float %1490, 1.000000e+00
  %1494 = fadd fast float %1491, 1.000000e+00
  %1495 = fadd fast float %1492, 1.000000e+00
  %1496 = fdiv fast float %1487, %1493
  %1497 = fdiv fast float %1488, %1494
  %1498 = fdiv fast float %1489, %1495
  %1499 = call float @dx.op.unary.f32(i32 23, float %1496)
  %1500 = call float @dx.op.unary.f32(i32 23, float %1497)
  %1501 = call float @dx.op.unary.f32(i32 23, float %1498)
  %1502 = fmul fast float %1499, 7.884375e+01
  %1503 = fmul fast float %1500, 7.884375e+01
  %1504 = fmul fast float %1501, 7.884375e+01
  %1505 = call float @dx.op.unary.f32(i32 21, float %1502)
  %1506 = call float @dx.op.unary.f32(i32 21, float %1503)
  %1507 = call float @dx.op.unary.f32(i32 21, float %1504)
  %1508 = fmul fast float %1505, 0x3FF9D1B6E0000000
  %1509 = call float @dx.op.tertiary.f32(i32 46, float 0xC00A965080000000, float %1506, float %1508)
  %1510 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFB5AEA60000000, float %1507, float %1509)
  %1511 = fmul fast float %1505, 0x40118322E0000000
  %1512 = call float @dx.op.tertiary.f32(i32 46, float 0xC010FB6EE0000000, float %1506, float %1511)
  %1513 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC0F68000000000, float %1507, float %1512)
  %1514 = fmul fast float %1510, %1510
  %1515 = fmul fast float %1513, %1513
  %1516 = fadd fast float %1515, %1514
  %1517 = call float @dx.op.unary.f32(i32 24, float %1516)
  %1518 = fmul fast float %1456, %1456
  %1519 = fmul fast float %1459, %1459
  %1520 = fadd fast float %1519, %1518
  %1521 = call float @dx.op.unary.f32(i32 24, float %1520)
  %1522 = fdiv fast float %1521, %1517
  %1523 = fcmp fast oeq float %1517, 0.000000e+00
  %1524 = select i1 %1523, float 1.000000e+00, float %1522
  %1525 = call float @dx.op.binary.f32(i32 36, float %1524, float 1.000000e+00)
  %1526 = call float @dx.op.binary.f32(i32 35, float %1525, float %1384)
  %1527 = fmul fast float %1526, %1510
  %1528 = fmul fast float %1526, %1513
  %1529 = fmul fast float %1394, 0x400638E380000000
  %1530 = call float @dx.op.unary.f32(i32 7, float %1529)
  %1531 = fsub fast float %1527, %1456
  %1532 = fsub fast float %1528, %1459
  %1533 = fmul fast float %1531, %1530
  %1534 = fmul fast float %1532, %1530
  %1535 = fadd fast float %1533, %1456
  %1536 = fadd fast float %1534, %1459
  %1537 = fmul fast float %1535, %1535
  %1538 = fmul fast float %1536, %1536
  %1539 = fadd fast float %1537, %1538
  %1540 = call float @dx.op.unary.f32(i32 24, float %1539)
  %1541 = fdiv fast float %1540, %1521
  %1542 = fcmp fast oeq float %1521, 0.000000e+00
  %1543 = select i1 %1542, float 1.000000e+00, float %1541
  %1544 = fmul fast float %1543, %1456
  %1545 = fmul fast float %1543, %1459
  %1546 = fsub fast float %1544, %1535
  %1547 = fsub fast float %1545, %1536
  %1548 = fmul fast float %1546, 5.000000e-01
  %1549 = fmul fast float %1547, 5.000000e-01
  %1550 = fadd fast float %1548, %1535
  %1551 = fadd fast float %1549, %1536
  %1552 = fmul fast float %1550, %1550
  %1553 = fmul fast float %1551, %1551
  %1554 = fadd fast float %1552, %1553
  %1555 = call float @dx.op.unary.f32(i32 24, float %1554)
  %1556 = fdiv fast float %1555, %1517
  %1557 = select i1 %1523, float 1.000000e+00, float %1556
  %1558 = fmul fast float %1557, %1510
  %1559 = fmul fast float %1557, %1513
  %1560 = fsub fast float %1550, %1558
  %1561 = fsub fast float %1551, %1559
  %1562 = fmul fast float %1560, %1530
  %1563 = fmul fast float %1561, %1530
  %1564 = fsub fast float %1558, %1550
  %1565 = fadd fast float %1564, %1562
  %1566 = fsub fast float %1559, %1551
  %1567 = fadd fast float %1566, %1563
  %1568 = fmul fast float %1565, %1386
  %1569 = fmul fast float %1567, %1386
  %1570 = fadd fast float %1568, %1550
  %1571 = fadd fast float %1569, %1551
  %1572 = fmul fast float %1570, %1570
  %1573 = fmul fast float %1571, %1571
  %1574 = fadd fast float %1572, %1573
  %1575 = call float @dx.op.unary.f32(i32 24, float %1574)
  %1576 = call float @dx.op.binary.f32(i32 35, float %1575, float 0x3F70624DE0000000)
  %1577 = fdiv fast float %1517, %1576
  %1578 = fmul fast float %1570, %1577
  %1579 = fmul fast float %1571, %1577
  %1580 = fsub fast float %1570, %1578
  %1581 = fsub fast float %1571, %1579
  %1582 = fmul fast float %1580, %1530
  %1583 = fmul fast float %1581, %1530
  %1584 = fsub fast float %1578, %1558
  %1585 = fadd fast float %1584, %1582
  %1586 = fsub fast float %1579, %1559
  %1587 = fadd fast float %1586, %1583
  %1588 = fmul fast float %1585, %1393
  %1589 = fmul fast float %1587, %1393
  %1590 = fadd fast float %1588, %1558
  %1591 = fadd fast float %1589, %1559
  %1592 = fmul fast float %1453, 0x3FEFFFFFE0000000
  %1593 = call float @dx.op.tertiary.f32(i32 46, float 0x3F81A044E0000000, float %1590, float %1592)
  %1594 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBC6CB180000000, float %1591, float %1593)
  %1595 = call float @dx.op.tertiary.f32(i32 46, float 0xBF81A044E0000000, float %1590, float %1592)
  %1596 = call float @dx.op.tertiary.f32(i32 46, float 0xBFBC6CB180000000, float %1591, float %1595)
  %1597 = fmul fast float %1453, 0x3FEFFFFF80000000
  %1598 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE1EBE640000000, float %1590, float %1597)
  %1599 = call float @dx.op.tertiary.f32(i32 46, float 0xBFD4853BA0000000, float %1591, float %1598)
  %1600 = call float @dx.op.unary.f32(i32 23, float %1594)
  %1601 = call float @dx.op.unary.f32(i32 23, float %1596)
  %1602 = call float @dx.op.unary.f32(i32 23, float %1599)
  %1603 = fmul fast float %1600, 0x3F89F9B580000000
  %1604 = fmul fast float %1601, 0x3F89F9B580000000
  %1605 = fmul fast float %1602, 0x3F89F9B580000000
  %1606 = call float @dx.op.unary.f32(i32 21, float %1603)
  %1607 = call float @dx.op.unary.f32(i32 21, float %1604)
  %1608 = call float @dx.op.unary.f32(i32 21, float %1605)
  %1609 = fadd fast float %1606, -8.359375e-01
  %1610 = fadd fast float %1607, -8.359375e-01
  %1611 = fadd fast float %1608, -8.359375e-01
  %1612 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1609)
  %1613 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1610)
  %1614 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1611)
  %1615 = fmul fast float %1606, 1.868750e+01
  %1616 = fmul fast float %1607, 1.868750e+01
  %1617 = fmul fast float %1608, 1.868750e+01
  %1618 = fsub fast float 0x4032DA0000000000, %1615
  %1619 = fsub fast float 0x4032DA0000000000, %1616
  %1620 = fsub fast float 0x4032DA0000000000, %1617
  %1621 = fdiv fast float %1612, %1618
  %1622 = fdiv fast float %1613, %1619
  %1623 = fdiv fast float %1614, %1620
  %1624 = call float @dx.op.unary.f32(i32 23, float %1621)
  %1625 = call float @dx.op.unary.f32(i32 23, float %1622)
  %1626 = call float @dx.op.unary.f32(i32 23, float %1623)
  %1627 = fmul fast float %1624, 0x40191C0D60000000
  %1628 = fmul fast float %1625, 0x40191C0D60000000
  %1629 = fmul fast float %1626, 0x40191C0D60000000
  %1630 = call float @dx.op.unary.f32(i32 21, float %1627)
  %1631 = call float @dx.op.unary.f32(i32 21, float %1628)
  %1632 = call float @dx.op.unary.f32(i32 21, float %1629)
  %1633 = fmul fast float %1631, 1.000000e+02
  %1634 = fmul fast float %1632, 1.000000e+02
  %1635 = fmul fast float %1630, 0x40830E32A0000000
  %1636 = call float @dx.op.tertiary.f32(i32 46, float 0xC014FEE480000000, float %1633, float %1635)
  %1637 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBF00C000000000, float %1634, float %1636)
  %1638 = fmul fast float %1630, 0xC0612E13C0000000
  %1639 = call float @dx.op.tertiary.f32(i32 46, float 0x4005040660000000, float %1633, float %1638)
  %1640 = call float @dx.op.tertiary.f32(i32 46, float 0xBFCFA47CA0000000, float %1634, float %1639)
  %1641 = fmul fast float %1630, 0xC017275AE0000000
  %1642 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC97F9100000000, float %1633, float %1641)
  %1643 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF4498380000000, float %1634, float %1642)
  br label %1644
; <label>:1644
  %1645 = phi float [ %1637, %1392 ], [ %1287, %1297 ]
  %1646 = phi float [ %1640, %1392 ], [ %1290, %1297 ]
  %1647 = phi float [ %1643, %1392 ], [ %1293, %1297 ]
  %1648 = call float @dx.op.dot3.f32(i32 55, float %1381, float %1382, float %1383, float 0x3FCB37C140000000, float 0x3FE6E2A960000000, float 0x3FB27B3220000000)
  %1649 = call float @dx.op.dot3.f32(i32 55, float %1645, float %1646, float %1647, float 0x3FCB37C140000000, float 0x3FE6E2A960000000, float 0x3FB27B3220000000)
  %1650 = fcmp fast olt float %1313, %1648
  br i1 %1650, label %1651, label %1653
; <label>:1651
  %1652 = fdiv fast float %1313, %1648
  br label %1660
; <label>:1653
  %1654 = fsub fast float %1313, %1648
  %1655 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1654)
  %1656 = fadd fast float %1655, %1649
  %1657 = fcmp fast ogt float %1649, 0.000000e+00
  %1658 = fdiv fast float %1656, %1649
  %1659 = select i1 %1657, float %1658, float 0.000000e+00
  br label %1660
; <label>:1660
  %1661 = phi float [ %1652, %1651 ], [ %1659, %1653 ]
  %1662 = fmul fast float %1661, %1645
  %1663 = fmul fast float %1661, %1646
  %1664 = fmul fast float %1661, %1647
  %1665 = fmul fast float %1662, 0x3FDA61D620000000
  %1666 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE129A2E0000000, float %1663, float %1665)
  %1667 = call float @dx.op.tertiary.f32(i32 46, float 0x3FAA572120000000, float %1664, float %1666)
  %1668 = fmul fast float %1662, 0x3FCB1FA760000000
  %1669 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE5C84A60000000, float %1663, float %1668)
  %1670 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBB7E5E00000000, float %1664, float %1669)
  %1671 = fmul fast float %1662, 0x3FB69AFD80000000
  %1672 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD207AE80000000, float %1663, float %1671)
  %1673 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE428C920000000, float %1664, float %1672)
  %1674 = call float @dx.op.unary.f32(i32 6, float %1667)
  %1675 = call float @dx.op.unary.f32(i32 6, float %1670)
  %1676 = call float @dx.op.unary.f32(i32 6, float %1673)
  %1677 = call float @dx.op.unary.f32(i32 23, float %1674)
  %1678 = call float @dx.op.unary.f32(i32 23, float %1675)
  %1679 = call float @dx.op.unary.f32(i32 23, float %1676)
  %1680 = fmul fast float %1677, 0x3FD5555560000000
  %1681 = fmul fast float %1678, 0x3FD5555560000000
  %1682 = fmul fast float %1679, 0x3FD5555560000000
  %1683 = call float @dx.op.unary.f32(i32 21, float %1680)
  %1684 = call float @dx.op.unary.f32(i32 21, float %1681)
  %1685 = call float @dx.op.unary.f32(i32 21, float %1682)
  %1686 = bitcast float %1667 to i32
  %1687 = bitcast float %1670 to i32
  %1688 = bitcast float %1673 to i32
  %1689 = and i32 %1686, -2147483648
  %1690 = and i32 %1687, -2147483648
  %1691 = and i32 %1688, -2147483648
  %1692 = bitcast float %1683 to i32
  %1693 = bitcast float %1684 to i32
  %1694 = bitcast float %1685 to i32
  %1695 = and i32 %1692, 2147483647
  %1696 = and i32 %1693, 2147483647
  %1697 = and i32 %1694, 2147483647
  %1698 = or i32 %1695, %1689
  %1699 = or i32 %1696, %1690
  %1700 = or i32 %1697, %1691
  %1701 = bitcast i32 %1698 to float
  %1702 = bitcast i32 %1699 to float
  %1703 = bitcast i32 %1700 to float
  %1704 = fmul fast float %1701, 0x3FCAF02A40000000
  %1705 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE9655120000000, float %1702, float %1704)
  %1706 = call float @dx.op.tertiary.f32(i32 46, float 0xBF70ADD9C0000000, float %1703, float %1705)
  %1707 = fmul fast float %1701, 0x3FFFA5E1C0000000
  %1708 = call float @dx.op.tertiary.f32(i32 46, float 0xC0036DC1C0000000, float %1702, float %1707)
  %1709 = call float @dx.op.tertiary.f32(i32 46, float 0x3FDCD68700000000, float %1703, float %1708)
  %1710 = fmul fast float %1701, 0x3F9A869680000000
  %1711 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE90C7760000000, float %1702, float %1710)
  %1712 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE9E0AC00000000, float %1703, float %1711)
  %1713 = fmul fast float %1645, 0x3FDA61D620000000
  %1714 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE129A2E0000000, float %1646, float %1713)
  %1715 = call float @dx.op.tertiary.f32(i32 46, float 0x3FAA572120000000, float %1647, float %1714)
  %1716 = fmul fast float %1645, 0x3FCB1FA760000000
  %1717 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE5C84A60000000, float %1646, float %1716)
  %1718 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBB7E5E00000000, float %1647, float %1717)
  %1719 = fmul fast float %1645, 0x3FB69AFD80000000
  %1720 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD207AE80000000, float %1646, float %1719)
  %1721 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE428C920000000, float %1647, float %1720)
  %1722 = call float @dx.op.unary.f32(i32 6, float %1715)
  %1723 = call float @dx.op.unary.f32(i32 6, float %1718)
  %1724 = call float @dx.op.unary.f32(i32 6, float %1721)
  %1725 = call float @dx.op.unary.f32(i32 23, float %1722)
  %1726 = call float @dx.op.unary.f32(i32 23, float %1723)
  %1727 = call float @dx.op.unary.f32(i32 23, float %1724)
  %1728 = fmul fast float %1725, 0x3FD5555560000000
  %1729 = fmul fast float %1726, 0x3FD5555560000000
  %1730 = fmul fast float %1727, 0x3FD5555560000000
  %1731 = call float @dx.op.unary.f32(i32 21, float %1728)
  %1732 = call float @dx.op.unary.f32(i32 21, float %1729)
  %1733 = call float @dx.op.unary.f32(i32 21, float %1730)
  %1734 = bitcast float %1715 to i32
  %1735 = bitcast float %1718 to i32
  %1736 = bitcast float %1721 to i32
  %1737 = and i32 %1734, -2147483648
  %1738 = and i32 %1735, -2147483648
  %1739 = and i32 %1736, -2147483648
  %1740 = bitcast float %1731 to i32
  %1741 = bitcast float %1732 to i32
  %1742 = bitcast float %1733 to i32
  %1743 = and i32 %1740, 2147483647
  %1744 = and i32 %1741, 2147483647
  %1745 = and i32 %1742, 2147483647
  %1746 = or i32 %1743, %1737
  %1747 = or i32 %1744, %1738
  %1748 = or i32 %1745, %1739
  %1749 = bitcast i32 %1746 to float
  %1750 = bitcast i32 %1747 to float
  %1751 = bitcast i32 %1748 to float
  %1752 = fmul fast float %1749, 0x3FFFA5E1C0000000
  %1753 = call float @dx.op.tertiary.f32(i32 46, float 0xC0036DC1C0000000, float %1750, float %1752)
  %1754 = call float @dx.op.tertiary.f32(i32 46, float 0x3FDCD68700000000, float %1751, float %1753)
  %1755 = fmul fast float %1749, 0x3F9A869680000000
  %1756 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE90C7760000000, float %1750, float %1755)
  %1757 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE9E0AC00000000, float %1751, float %1756)
  %1758 = fmul fast float %1709, %1709
  %1759 = fmul fast float %1712, %1712
  %1760 = fadd fast float %1759, %1758
  %1761 = call float @dx.op.unary.f32(i32 24, float %1760)
  %1762 = fmul fast float %1754, %1754
  %1763 = fmul fast float %1757, %1757
  %1764 = fadd fast float %1763, %1762
  %1765 = call float @dx.op.unary.f32(i32 24, float %1764)
  %1766 = fdiv fast float %1761, %1765
  %1767 = fcmp fast oeq float %1765, 0.000000e+00
  %1768 = select i1 %1767, float 1.000000e+00, float %1766
  %1769 = fmul fast float %1768, %1754
  %1770 = fmul fast float %1768, %1757
  %1771 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD95D9920000000, float %1769, float %1706)
  %1772 = call float @dx.op.tertiary.f32(i32 46, float 0x3FCB9F7520000000, float %1770, float %1771)
  %1773 = call float @dx.op.tertiary.f32(i32 46, float 0xBFBB061180000000, float %1769, float %1706)
  %1774 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB058BF40000000, float %1770, float %1773)
  %1775 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB6E86F60000000, float %1769, float %1706)
  %1776 = call float @dx.op.tertiary.f32(i32 46, float 0xBFF4A9ECC0000000, float %1770, float %1775)
  %1777 = fmul fast float %1772, %1772
  %1778 = fmul fast float %1774, %1774
  %1779 = fmul fast float %1776, %1776
  %1780 = fmul fast float %1777, %1772
  %1781 = fmul fast float %1778, %1774
  %1782 = fmul fast float %1779, %1776
  %1783 = fmul fast float %1780, 0x40104E9560000000
  %1784 = call float @dx.op.tertiary.f32(i32 46, float 0xC00A763180000000, float %1781, float %1783)
  %1785 = call float @dx.op.tertiary.f32(i32 46, float 0x3FCD906C40000000, float %1782, float %1784)
  %1786 = fmul fast float %1780, 0xBFF44B85A0000000
  %1787 = call float @dx.op.tertiary.f32(i32 46, float 0x4004E0C880000000, float %1781, float %1786)
  %1788 = call float @dx.op.tertiary.f32(i32 46, float 0xBFD5D82D40000000, float %1782, float %1787)
  %1789 = fmul fast float %1780, 0xBF712FEA60000000
  %1790 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE68267C0000000, float %1781, float %1789)
  %1791 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFB5263C0000000, float %1782, float %1790)
  %1792 = fmul fast float %1785, 0x3FE39E7E80000000
  %1793 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD5BABF40000000, float %1788, float %1792)
  %1794 = call float @dx.op.tertiary.f32(i32 46, float 0x3FA8421EA0000000, float %1791, float %1793)
  %1795 = fmul fast float %1785, 0x3FB1F83740000000
  %1796 = call float @dx.op.tertiary.f32(i32 46, float 0x3FED52C560000000, float %1788, float %1795)
  %1797 = call float @dx.op.tertiary.f32(i32 46, float 0x3F8B8CEE60000000, float %1791, float %1796)
  %1798 = fmul fast float %1785, 0x3F951C4100000000
  %1799 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBC0CC3C0000000, float %1788, float %1798)
  %1800 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEBD58580000000, float %1791, float %1799)
  %1801 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1794)
  %1802 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1797)
  %1803 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %1800)
  %1804 = fmul fast float %1801, 0x3FFB47E380000000
  %1805 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE3E5B8A0000000, float %1802, float %1804)
  %1806 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB5507420000000, float %1803, float %1805)
  %1807 = fmul fast float %1801, 0xBFC0AC3E00000000
  %1808 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF240BC80000000, float %1802, float %1807)
  %1809 = call float @dx.op.tertiary.f32(i32 46, float 0xBF859A5B60000000, float %1803, float %1808)
  %1810 = fmul fast float %1801, 0xBF98945600000000
  %1811 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC0820E20000000, float %1802, float %1810)
  %1812 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF2729320000000, float %1803, float %1811)
  %1813 = fsub fast float %1806, %1305
  %1814 = fsub fast float %1809, %1308
  %1815 = fsub fast float %1812, %1311
  %1816 = fmul fast float %1813, %489
  %1817 = fmul fast float %1814, %489
  %1818 = fmul fast float %1815, %489
  %1819 = fadd fast float %1816, %1305
  %1820 = fadd fast float %1817, %1308
  %1821 = fadd fast float %1818, %1311
  br label %1832
; <label>:1822
  %1823 = fmul fast float %695, 0x3FFB47E380000000
  %1824 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE3E5B8A0000000, float %696, float %1823)
  %1825 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB5507420000000, float %697, float %1824)
  %1826 = fmul fast float %695, 0xBFC0AC3E00000000
  %1827 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF240BC80000000, float %696, float %1826)
  %1828 = call float @dx.op.tertiary.f32(i32 46, float 0xBF859A5B60000000, float %697, float %1827)
  %1829 = fmul fast float %695, 0xBF98945600000000
  %1830 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC0820E20000000, float %696, float %1829)
  %1831 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF2729320000000, float %697, float %1830)
  br label %1832
; <label>:1832
  %1833 = phi float [ %1819, %1660 ], [ %1825, %1822 ]
  %1834 = phi float [ %1820, %1660 ], [ %1828, %1822 ]
  %1835 = phi float [ %1821, %1660 ], [ %1831, %1822 ]
  %1836 = call float @dx.op.binary.f32(i32 35, float %1833, float 0.000000e+00)
  %1837 = call float @dx.op.binary.f32(i32 35, float %1834, float 0.000000e+00)
  %1838 = call float @dx.op.binary.f32(i32 35, float %1835, float 0.000000e+00)
  %1839 = icmp eq i32 %27, 6
  %1840 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 4)
  %1841 = extractvalue %dx.types.CBufRet.f32 %1840, 1
  br i1 %1839, label %1842, label %2650
; <label>:1842
  %1843 = fcmp fast ogt float %1841, 5.000000e-01
  br i1 %1843, label %1844, label %1864
; <label>:1844
  %1845 = fcmp fast ogt float %1841, 1.500000e+00
  %1846 = call float @dx.op.unary.f32(i32 6, float %80)
  %1847 = select i1 %1845, float 0x3FDAAAAAA0000000, float 0x3FDD1745C0000000
  %1848 = call float @dx.op.unary.f32(i32 23, float %1846)
  %1849 = fmul fast float %1848, %1847
  %1850 = call float @dx.op.unary.f32(i32 21, float %1849)
  %1851 = call float @dx.op.tertiary.f32(i32 46, float %1850, float 0x3FEE54EDE0000000, float 0x3FAAB12340000000)
  %1852 = call float @dx.op.unary.f32(i32 23, float %1851)
  %1853 = fmul fast float %1852, 0x4003333340000000
  %1854 = call float @dx.op.unary.f32(i32 21, float %1853)
  %1855 = fmul fast float %1850, 0x3FB3D07220000000
  %1856 = fcmp fast ole float %1850, 0x3FA4B5DCC0000000
  %1857 = select i1 %1856, float %1855, float %1854
  %1858 = bitcast float %80 to i32
  %1859 = and i32 %1858, -2147483648
  %1860 = bitcast float %1857 to i32
  %1861 = and i32 %1860, 2147483647
  %1862 = or i32 %1861, %1859
  %1863 = bitcast i32 %1862 to float
  br label %1864
; <label>:1864
  %1865 = phi float [ %1863, %1844 ], [ %80, %1842 ]
  %1866 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %1867 = extractvalue %dx.types.CBufRet.f32 %1866, 0
  %1868 = extractvalue %dx.types.CBufRet.f32 %28, 3
  %1869 = extractvalue %dx.types.CBufRet.f32 %28, 2
  %1870 = extractvalue %dx.types.CBufRet.f32 %28, 1
  %1871 = fmul fast float %1836, %29
  %1872 = fmul fast float %1837, %29
  %1873 = fmul fast float %1838, %29
  %1874 = fmul fast float %1871, 0x3FDA649C60000000
  %1875 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD6E2A960000000, float %1872, float %1874)
  %1876 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC719FEA0000000, float %1873, float %1875)
  %1877 = fmul fast float %1871, 0x3FCB37C140000000
  %1878 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE6E2A960000000, float %1872, float %1877)
  %1879 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB27B3220000000, float %1873, float %1878)
  %1880 = fmul fast float %1871, 0x3F93CB7540000000
  %1881 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBE838CA0000000, float %1872, float %1880)
  %1882 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEE6AC260000000, float %1873, float %1881)
  %1883 = fmul fast float %1876, 0x3FD1175A20000000
  %1884 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEB1C4120000000, float %1879, float %1883)
  %1885 = call float @dx.op.tertiary.f32(i32 46, float 0xBFA1C4BEA0000000, float %1882, float %1884)
  %1886 = fmul fast float %1876, 0xBFD8C5BC60000000
  %1887 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF2A599E0000000, float %1879, float %1886)
  %1888 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBA5FB4E0000000, float %1882, float %1887)
  %1889 = fmul fast float %1876, 0x3F9B5E87E0000000
  %1890 = call float @dx.op.tertiary.f32(i32 46, float 0xBF9BF24140000000, float %1879, float %1889)
  %1891 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE1110340000000, float %1882, float %1890)
  %1892 = fmul fast float %1865, 0x3FDA649C60000000
  %1893 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD6E2A960000000, float %1865, float %1892)
  %1894 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC719FEA0000000, float %1865, float %1893)
  %1895 = fmul fast float %1865, 0x3FCB37C140000000
  %1896 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE6E2A960000000, float %1865, float %1895)
  %1897 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB27B3220000000, float %1865, float %1896)
  %1898 = fmul fast float %1865, 0x3F93CB7540000000
  %1899 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBE838CA0000000, float %1865, float %1898)
  %1900 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEE6AC260000000, float %1865, float %1899)
  %1901 = fmul fast float %1894, 0x3FD1175A20000000
  %1902 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEB1C4120000000, float %1897, float %1901)
  %1903 = call float @dx.op.tertiary.f32(i32 46, float 0xBFA1C4BEA0000000, float %1900, float %1902)
  %1904 = fmul fast float %1894, 0xBFD8C5BC60000000
  %1905 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF2A599E0000000, float %1897, float %1904)
  %1906 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBA5FB4E0000000, float %1900, float %1905)
  %1907 = fmul fast float %1894, 0x3F9B5E87E0000000
  %1908 = call float @dx.op.tertiary.f32(i32 46, float 0xBF9BF24140000000, float %1897, float %1907)
  %1909 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE1110340000000, float %1900, float %1908)
  %1910 = call float @dx.op.binary.f32(i32 35, float %1868, float 0x3EB0C6F7A0000000)
  %1911 = call float @dx.op.unary.f32(i32 6, float %1885)
  %1912 = call float @dx.op.unary.f32(i32 6, float %1888)
  %1913 = call float @dx.op.unary.f32(i32 6, float %1891)
  %1914 = fcmp fast une float %1870, 1.000000e+00
  br i1 %1914, label %1915, label %1977
; <label>:1915
  %1916 = fmul fast float %1911, 0x4014E69AA0000000
  %1917 = fmul fast float %1912, 0x40186D5740000000
  %1918 = fmul fast float %1913, 0x4023313A80000000
  %1919 = call float @dx.op.unary.f32(i32 6, float %1916)
  %1920 = call float @dx.op.unary.f32(i32 6, float %1917)
  %1921 = call float @dx.op.unary.f32(i32 6, float %1918)
  %1922 = fcmp fast ogt float %1870, 1.000000e+00
  %1923 = call float @dx.op.unary.f32(i32 23, float %1919)
  %1924 = call float @dx.op.unary.f32(i32 23, float %1920)
  %1925 = call float @dx.op.unary.f32(i32 23, float %1921)
  br i1 %1922, label %1926, label %1948
; <label>:1926
  %1927 = fmul fast float %1923, %1870
  %1928 = fmul fast float %1924, %1870
  %1929 = fmul fast float %1925, %1870
  %1930 = call float @dx.op.unary.f32(i32 21, float %1927)
  %1931 = call float @dx.op.unary.f32(i32 21, float %1928)
  %1932 = call float @dx.op.unary.f32(i32 21, float %1929)
  %1933 = fmul fast float %1930, 0x3FC87F2600000000
  %1934 = fmul fast float %1931, 0x3FC4F5D740000000
  %1935 = fmul fast float %1932, 0x3FBAAD67E0000000
  %1936 = fsub fast float %1933, %1911
  %1937 = fsub fast float %1934, %1912
  %1938 = fsub fast float %1935, %1913
  %1939 = fmul fast float %1936, %1911
  %1940 = fmul fast float %1937, %1912
  %1941 = fmul fast float %1938, %1913
  %1942 = fadd fast float %1939, %1911
  %1943 = fadd fast float %1940, %1912
  %1944 = fadd fast float %1941, %1913
  %1945 = call float @dx.op.binary.f32(i32 35, float %1911, float %1942)
  %1946 = call float @dx.op.binary.f32(i32 35, float %1912, float %1943)
  %1947 = call float @dx.op.binary.f32(i32 35, float %1913, float %1944)
  br label %1977
; <label>:1948
  %1949 = fsub fast float 2.000000e+00, %1870
  %1950 = fmul fast float %1923, %1949
  %1951 = fmul fast float %1924, %1949
  %1952 = fmul fast float %1925, %1949
  %1953 = call float @dx.op.unary.f32(i32 21, float %1950)
  %1954 = call float @dx.op.unary.f32(i32 21, float %1951)
  %1955 = call float @dx.op.unary.f32(i32 21, float %1952)
  %1956 = fmul fast float %1953, 0x3FC87F2600000000
  %1957 = fmul fast float %1954, 0x3FC4F5D740000000
  %1958 = fmul fast float %1955, 0x3FBAAD67E0000000
  %1959 = fsub fast float 1.000000e+00, %1911
  %1960 = fadd fast float %1956, %1959
  %1961 = fsub fast float 1.000000e+00, %1912
  %1962 = fadd fast float %1957, %1961
  %1963 = fsub fast float 1.000000e+00, %1913
  %1964 = fadd fast float %1958, %1963
  %1965 = fdiv fast float %1911, %1960
  %1966 = fcmp fast oeq float %1960, 0.000000e+00
  %1967 = select i1 %1966, float %1911, float %1965
  %1968 = fdiv fast float %1912, %1962
  %1969 = fcmp fast oeq float %1962, 0.000000e+00
  %1970 = select i1 %1969, float %1912, float %1968
  %1971 = fdiv fast float %1913, %1964
  %1972 = fcmp fast oeq float %1964, 0.000000e+00
  %1973 = select i1 %1972, float %1913, float %1971
  %1974 = call float @dx.op.binary.f32(i32 36, float %1911, float %1967)
  %1975 = call float @dx.op.binary.f32(i32 36, float %1912, float %1970)
  %1976 = call float @dx.op.binary.f32(i32 36, float %1913, float %1973)
  br label %1977
; <label>:1977
  %1978 = phi float [ %1945, %1926 ], [ %1974, %1948 ], [ %1911, %1864 ]
  %1979 = phi float [ %1946, %1926 ], [ %1975, %1948 ], [ %1912, %1864 ]
  %1980 = phi float [ %1947, %1926 ], [ %1976, %1948 ], [ %1913, %1864 ]
  %1981 = fcmp fast une float %1869, 1.000000e+00
  br i1 %1981, label %1982, label %2050
; <label>:1982
  %1983 = fmul fast float %1978, 0x4014E69AA0000000
  %1984 = fmul fast float %1979, 0x40186D5740000000
  %1985 = fmul fast float %1980, 0x4023313A80000000
  %1986 = call float @dx.op.unary.f32(i32 6, float %1983)
  %1987 = call float @dx.op.unary.f32(i32 6, float %1984)
  %1988 = call float @dx.op.unary.f32(i32 6, float %1985)
  %1989 = fcmp fast ogt float %1869, 1.000000e+00
  %1990 = call float @dx.op.unary.f32(i32 23, float %1986)
  %1991 = call float @dx.op.unary.f32(i32 23, float %1987)
  %1992 = call float @dx.op.unary.f32(i32 23, float %1988)
  %1993 = fmul fast float %1978, 0x3FC87F2600000000
  %1994 = fmul fast float %1979, 0x3FC4F5D740000000
  %1995 = fmul fast float %1980, 0x3FBAAD67E0000000
  br i1 %1989, label %1996, label %2021
; <label>:1996
  %1997 = fmul fast float %1990, %1869
  %1998 = fmul fast float %1991, %1869
  %1999 = fmul fast float %1992, %1869
  %2000 = call float @dx.op.unary.f32(i32 21, float %1997)
  %2001 = call float @dx.op.unary.f32(i32 21, float %1998)
  %2002 = call float @dx.op.unary.f32(i32 21, float %1999)
  %2003 = fdiv fast float %1993, %2000
  %2004 = fcmp fast oeq float %2000, 0.000000e+00
  %2005 = fdiv fast float %1994, %2001
  %2006 = fcmp fast oeq float %2001, 0.000000e+00
  %2007 = fdiv fast float %1995, %2002
  %2008 = fcmp fast oeq float %2002, 0.000000e+00
  %2009 = fadd fast float %2003, 1.000000e+00
  %2010 = select i1 %2004, float 1.000000e+00, float %2009
  %2011 = fadd fast float %2005, 1.000000e+00
  %2012 = select i1 %2006, float 1.000000e+00, float %2011
  %2013 = fadd fast float %2007, 1.000000e+00
  %2014 = select i1 %2008, float 1.000000e+00, float %2013
  %2015 = fmul fast float %2010, %1978
  %2016 = fmul fast float %2012, %1979
  %2017 = fmul fast float %2014, %1980
  %2018 = call float @dx.op.binary.f32(i32 35, float %1978, float %2015)
  %2019 = call float @dx.op.binary.f32(i32 35, float %1979, float %2016)
  %2020 = call float @dx.op.binary.f32(i32 35, float %1980, float %2017)
  br label %2050
; <label>:2021
  %2022 = fsub fast float 2.000000e+00, %1869
  %2023 = fmul fast float %1990, %2022
  %2024 = fmul fast float %1991, %2022
  %2025 = fmul fast float %1992, %2022
  %2026 = call float @dx.op.unary.f32(i32 21, float %2023)
  %2027 = call float @dx.op.unary.f32(i32 21, float %2024)
  %2028 = call float @dx.op.unary.f32(i32 21, float %2025)
  %2029 = fdiv fast float %1993, %2026
  %2030 = fcmp fast oeq float %2026, 0.000000e+00
  %2031 = fdiv fast float %1994, %2027
  %2032 = fcmp fast oeq float %2027, 0.000000e+00
  %2033 = fdiv fast float %1995, %2028
  %2034 = fcmp fast oeq float %2028, 0.000000e+00
  %2035 = fsub fast float 1.000000e+00, %2029
  %2036 = select i1 %2030, float 1.000000e+00, float %2035
  %2037 = fsub fast float 1.000000e+00, %2031
  %2038 = select i1 %2032, float 1.000000e+00, float %2037
  %2039 = fsub fast float 1.000000e+00, %2033
  %2040 = select i1 %2034, float 1.000000e+00, float %2039
  %2041 = fmul fast float %2036, %1978
  %2042 = fmul fast float %2038, %1979
  %2043 = fmul fast float %2040, %1980
  %2044 = call float @dx.op.binary.f32(i32 35, float %2041, float 0.000000e+00)
  %2045 = call float @dx.op.binary.f32(i32 35, float %2042, float 0.000000e+00)
  %2046 = call float @dx.op.binary.f32(i32 35, float %2043, float 0.000000e+00)
  %2047 = call float @dx.op.binary.f32(i32 36, float %2044, float %1978)
  %2048 = call float @dx.op.binary.f32(i32 36, float %2045, float %1979)
  %2049 = call float @dx.op.binary.f32(i32 36, float %2046, float %1980)
  br label %2050
; <label>:2050
  %2051 = phi float [ %2018, %1996 ], [ %2047, %2021 ], [ %1978, %1977 ]
  %2052 = phi float [ %2019, %1996 ], [ %2048, %2021 ], [ %1979, %1977 ]
  %2053 = phi float [ %2020, %1996 ], [ %2049, %2021 ], [ %1980, %1977 ]
  %2054 = call float @dx.op.binary.f32(i32 35, float %1867, float 0x3EB0C6F7A0000000)
  %2055 = fdiv fast float %2054, %1910
  %2056 = fcmp fast oeq float %1910, 0.000000e+00
  %2057 = select i1 %2056, float 1.000000e+00, float %2055
  %2058 = fadd fast float %2057, -1.000000e+00
  %2059 = call float @dx.op.unary.f32(i32 6, float %2058)
  %2060 = fcmp fast ugt float %2059, 0x3EE4F8B580000000
  br i1 %2060, label %2061, label %2085
; <label>:2061
  %2062 = fmul fast float %2051, 0x400CD6CAE0000000
  %2063 = fmul fast float %2052, 0x40010459E0000000
  %2064 = fmul fast float %2053, 0x3FD6D25F60000000
  %2065 = fadd fast float %2063, %2062
  %2066 = call float @dx.op.binary.f32(i32 35, float %2065, float 0.000000e+00)
  %2067 = fdiv fast float 1.000000e+00, %2066
  %2068 = fcmp fast oeq float %2066, 0.000000e+00
  %2069 = select i1 %2068, float 0.000000e+00, float %2067
  %2070 = fmul fast float %2069, %2062
  %2071 = fmul fast float %2064, %2069
  %2072 = fadd fast float %2070, 0xBFE5439A80000000
  %2073 = fadd fast float %2071, 0xBFA2534680000000
  %2074 = fmul fast float %2072, %2057
  %2075 = fmul fast float %2073, %2057
  %2076 = fadd fast float %2074, 0x3FE5439A80000000
  %2077 = fadd fast float %2075, 0x3FA2534680000000
  %2078 = fsub fast float 0x3FD578CB00000000, %2074
  %2079 = fmul fast float %2066, 0x3FD1C0F380000000
  %2080 = fmul fast float %2079, %2076
  %2081 = fmul fast float %2066, 0x3FDE166AC0000000
  %2082 = fmul fast float %2081, %2078
  %2083 = fmul fast float %2066, 0x40066F49E0000000
  %2084 = fmul fast float %2083, %2077
  br label %2085
; <label>:2085
  %2086 = phi float [ %2080, %2061 ], [ %2051, %2050 ]
  %2087 = phi float [ %2082, %2061 ], [ %2052, %2050 ]
  %2088 = phi float [ %2084, %2061 ], [ %2053, %2050 ]
  %2089 = bitcast float %1885 to i32
  %2090 = bitcast float %1888 to i32
  %2091 = bitcast float %1891 to i32
  %2092 = and i32 %2089, -2147483648
  %2093 = and i32 %2090, -2147483648
  %2094 = and i32 %2091, -2147483648
  %2095 = bitcast float %2086 to i32
  %2096 = bitcast float %2087 to i32
  %2097 = bitcast float %2088 to i32
  %2098 = and i32 %2095, 2147483647
  %2099 = and i32 %2096, 2147483647
  %2100 = and i32 %2097, 2147483647
  %2101 = or i32 %2098, %2092
  %2102 = or i32 %2099, %2093
  %2103 = or i32 %2100, %2094
  %2104 = bitcast i32 %2101 to float
  %2105 = bitcast i32 %2102 to float
  %2106 = bitcast i32 %2103 to float
  %2107 = fmul fast float %1903, 0x3FE613AEE0000000
  %2108 = fmul fast float %1906, 0x3FD64AE7E0000000
  %2109 = fadd fast float %2108, %2107
  %2110 = call float @dx.op.binary.f32(i32 35, float %2109, float 0x3EB0C6F7A0000000)
  %2111 = call float @dx.op.binary.f32(i32 35, float %2110, float 0x3EB0C6F7A0000000)
  %2112 = fmul fast float %2111, 0x401527EAA0000000
  %2113 = call float @dx.op.binary.f32(i32 35, float %2112, float 0x3FF0000100000000)
  %2114 = call float @dx.op.unary.f32(i32 23, float %2113)
  %2115 = fmul fast float %2114, 0x3FD3441360000000
  %2116 = call float @dx.op.binary.f32(i32 35, float %2115, float 0x3EB0C6F7A0000000)
  %2117 = fdiv fast float 0x3FFD9999A0000000, %2116
  %2118 = call float @dx.op.binary.f32(i32 35, float %2117, float 1.000000e+00)
  %2119 = call float @dx.op.binary.f32(i32 35, float %2118, float 0x3EB0C6F7A0000000)
  %2120 = fdiv fast float 1.000000e+00, %2119
  %2121 = call float @dx.op.binary.f32(i32 35, float %1903, float 0x3EB0C6F7A0000000)
  %2122 = call float @dx.op.binary.f32(i32 35, float %1906, float 0x3EB0C6F7A0000000)
  %2123 = call float @dx.op.binary.f32(i32 35, float %1909, float 0x3EB0C6F7A0000000)
  %2124 = fdiv fast float 0x3FC87F2600000000, %2121
  %2125 = fdiv fast float 0x3FC4F5D740000000, %2122
  %2126 = fdiv fast float 0x3FBAAD67E0000000, %2123
  %2127 = call float @dx.op.binary.f32(i32 35, float %2124, float 0x3EB0C6F7A0000000)
  %2128 = call float @dx.op.binary.f32(i32 35, float %2125, float 0x3EB0C6F7A0000000)
  %2129 = call float @dx.op.binary.f32(i32 35, float %2126, float 0x3EB0C6F7A0000000)
  %2130 = call float @dx.op.unary.f32(i32 23, float %2127)
  %2131 = call float @dx.op.unary.f32(i32 23, float %2128)
  %2132 = call float @dx.op.unary.f32(i32 23, float %2129)
  %2133 = fmul fast float %2130, %2119
  %2134 = fmul fast float %2131, %2119
  %2135 = fmul fast float %2132, %2119
  %2136 = call float @dx.op.unary.f32(i32 21, float %2133)
  %2137 = call float @dx.op.unary.f32(i32 21, float %2134)
  %2138 = call float @dx.op.unary.f32(i32 21, float %2135)
  %2139 = fsub fast float 1.000000e+00, %2136
  %2140 = fsub fast float 1.000000e+00, %2137
  %2141 = fsub fast float 1.000000e+00, %2138
  %2142 = call float @dx.op.binary.f32(i32 35, float %2139, float 0x3EB0C6F7A0000000)
  %2143 = call float @dx.op.binary.f32(i32 35, float %2140, float 0x3EB0C6F7A0000000)
  %2144 = call float @dx.op.binary.f32(i32 35, float %2141, float 0x3EB0C6F7A0000000)
  %2145 = fdiv fast float %1910, %2142
  %2146 = fdiv fast float %1910, %2143
  %2147 = fdiv fast float %1910, %2144
  %2148 = fmul fast float %2145, %2119
  %2149 = fmul fast float %2146, %2119
  %2150 = fmul fast float %2147, %2119
  %2151 = fmul fast float %2086, 0x4014E69AA0000000
  %2152 = fmul fast float %2087, 0x40186D5740000000
  %2153 = fmul fast float %2088, 0x4023313A80000000
  %2154 = call float @dx.op.binary.f32(i32 35, float %2151, float 0x3EB0C6F7A0000000)
  %2155 = call float @dx.op.binary.f32(i32 35, float %2152, float 0x3EB0C6F7A0000000)
  %2156 = call float @dx.op.binary.f32(i32 35, float %2153, float 0x3EB0C6F7A0000000)
  %2157 = call float @dx.op.unary.f32(i32 23, float %2154)
  %2158 = call float @dx.op.unary.f32(i32 23, float %2155)
  %2159 = call float @dx.op.unary.f32(i32 23, float %2156)
  %2160 = fmul fast float %2148, %2157
  %2161 = fmul fast float %2149, %2158
  %2162 = fmul fast float %2150, %2159
  %2163 = call float @dx.op.unary.f32(i32 21, float %2160)
  %2164 = call float @dx.op.unary.f32(i32 21, float %2161)
  %2165 = call float @dx.op.unary.f32(i32 21, float %2162)
  %2166 = fmul fast float %1903, 0x4014E69AA0000000
  %2167 = fmul fast float %1906, 0x40186D5740000000
  %2168 = fmul fast float %1909, 0x4023313A80000000
  %2169 = call float @dx.op.binary.f32(i32 35, float %2166, float 0x3EB0C6F7A0000000)
  %2170 = call float @dx.op.binary.f32(i32 35, float %2167, float 0x3EB0C6F7A0000000)
  %2171 = call float @dx.op.binary.f32(i32 35, float %2168, float 0x3EB0C6F7A0000000)
  %2172 = call float @dx.op.unary.f32(i32 23, float %2169)
  %2173 = call float @dx.op.unary.f32(i32 23, float %2170)
  %2174 = call float @dx.op.unary.f32(i32 23, float %2171)
  %2175 = fmul fast float %2172, %2119
  %2176 = fmul fast float %2173, %2119
  %2177 = fmul fast float %2174, %2119
  %2178 = call float @dx.op.unary.f32(i32 21, float %2175)
  %2179 = call float @dx.op.unary.f32(i32 21, float %2176)
  %2180 = call float @dx.op.unary.f32(i32 21, float %2177)
  %2181 = fadd fast float %2163, -1.000000e+00
  %2182 = fadd fast float %2181, %2178
  %2183 = fadd fast float %2164, -1.000000e+00
  %2184 = fadd fast float %2183, %2179
  %2185 = fadd fast float %2165, -1.000000e+00
  %2186 = fadd fast float %2185, %2180
  %2187 = call float @dx.op.binary.f32(i32 35, float %2182, float 0x3EB0C6F7A0000000)
  %2188 = call float @dx.op.binary.f32(i32 35, float %2184, float 0x3EB0C6F7A0000000)
  %2189 = call float @dx.op.binary.f32(i32 35, float %2186, float 0x3EB0C6F7A0000000)
  %2190 = fdiv fast float %2163, %2187
  %2191 = fdiv fast float %2164, %2188
  %2192 = fdiv fast float %2165, %2189
  %2193 = call float @dx.op.unary.f32(i32 23, float %2190)
  %2194 = call float @dx.op.unary.f32(i32 23, float %2191)
  %2195 = call float @dx.op.unary.f32(i32 23, float %2192)
  %2196 = fmul fast float %2193, %2120
  %2197 = fmul fast float %2194, %2120
  %2198 = fmul fast float %2195, %2120
  %2199 = call float @dx.op.unary.f32(i32 21, float %2196)
  %2200 = call float @dx.op.unary.f32(i32 21, float %2197)
  %2201 = call float @dx.op.unary.f32(i32 21, float %2198)
  %2202 = fmul fast float %2199, %1903
  %2203 = fmul fast float %2200, %1906
  %2204 = fmul fast float %2201, %1909
  %2205 = bitcast float %2202 to i32
  %2206 = bitcast float %2203 to i32
  %2207 = bitcast float %2204 to i32
  %2208 = and i32 %2205, 2147483647
  %2209 = and i32 %2206, 2147483647
  %2210 = and i32 %2207, 2147483647
  %2211 = or i32 %2208, %2092
  %2212 = or i32 %2209, %2093
  %2213 = or i32 %2210, %2094
  %2214 = bitcast i32 %2211 to float
  %2215 = bitcast i32 %2212 to float
  %2216 = bitcast i32 %2213 to float
  %2217 = fmul fast float %2214, 0x400CD6CAE0000000
  %2218 = fmul fast float %2215, 0x40010459E0000000
  %2219 = fmul fast float %2216, 0x3FD6D25F60000000
  %2220 = fmul fast float %2104, 0x400CD6CAE0000000
  %2221 = fmul fast float %2105, 0x40010459E0000000
  %2222 = fmul fast float %2106, 0x3FD6D25F60000000
  %2223 = fadd fast float %2221, %2220
  %2224 = call float @dx.op.binary.f32(i32 35, float %2223, float 0.000000e+00)
  %2225 = fdiv fast float 1.000000e+00, %2224
  %2226 = fcmp fast oeq float %2224, 0.000000e+00
  %2227 = select i1 %2226, float 0.000000e+00, float %2225
  %2228 = fmul fast float %2227, %2220
  %2229 = fmul fast float %2222, %2227
  %2230 = fadd fast float %2228, 0xBFE5439A80000000
  %2231 = fadd fast float %2229, 0xBFA2534680000000
  %2232 = fadd fast float %2218, %2217
  %2233 = call float @dx.op.binary.f32(i32 35, float %2232, float 0.000000e+00)
  %2234 = fdiv fast float 1.000000e+00, %2233
  %2235 = fcmp fast oeq float %2233, 0.000000e+00
  %2236 = select i1 %2235, float 0.000000e+00, float %2234
  %2237 = fmul fast float %2236, %2217
  %2238 = fmul fast float %2219, %2236
  %2239 = fadd fast float %2237, 0xBFE5439A80000000
  %2240 = fadd fast float %2238, 0xBFA2534680000000
  %2241 = call float @dx.op.dot2.f32(i32 54, float %2239, float %2240, float %2239, float %2240)
  %2242 = call float @dx.op.binary.f32(i32 35, float %2241, float 0x3E7AD7F2A0000000)
  %2243 = call float @dx.op.unary.f32(i32 25, float %2242)
  %2244 = fmul fast float %2243, %2241
  %2245 = call float @dx.op.dot2.f32(i32 54, float %2230, float %2231, float %2230, float %2231)
  %2246 = call float @dx.op.binary.f32(i32 35, float %2245, float 0x3E7AD7F2A0000000)
  %2247 = call float @dx.op.unary.f32(i32 25, float %2246)
  %2248 = fmul fast float %2247, %2244
  %2249 = fmul fast float %2248, %2230
  %2250 = fmul fast float %2248, %2231
  %2251 = fsub fast float %2249, %2239
  %2252 = fsub fast float %2250, %2240
  %2253 = fmul fast float %2251, 5.000000e-01
  %2254 = fmul fast float %2252, 5.000000e-01
  %2255 = fadd fast float %2253, %2239
  %2256 = fadd fast float %2254, %2240
  %2257 = call float @dx.op.dot2.f32(i32 54, float %2255, float %2256, float %2255, float %2256)
  %2258 = call float @dx.op.binary.f32(i32 35, float %2257, float 0x3E7AD7F2A0000000)
  %2259 = call float @dx.op.unary.f32(i32 25, float %2258)
  %2260 = fmul fast float %2259, %2244
  %2261 = fmul fast float %2255, %2260
  %2262 = fmul fast float %2256, %2260
  %2263 = fadd fast float %2261, 0x3FE5439A80000000
  %2264 = fadd fast float %2262, 0x3FA2534680000000
  %2265 = fadd fast float %2220, 0xBFE613AEE0000000
  %2266 = fmul fast float %2105, 0x4010DA3280000000
  %2267 = fsub fast float 0x3FE613AEE0000000, %2266
  %2268 = fadd fast float %2267, %2265
  %2269 = fmul fast float %2106, 0x4023ED0900000000
  %2270 = fsub fast float 0xBFE613AEC0000000, %2221
  %2271 = fsub fast float %2270, %2265
  %2272 = fadd fast float %2271, %2269
  %2273 = fmul fast float %2268, 0x3FEED264A0000000
  %2274 = fmul fast float %2272, 0x3FEED264A0000000
  %2275 = call float @dx.op.unary.f32(i32 6, float %2104)
  %2276 = call float @dx.op.unary.f32(i32 6, float %2105)
  %2277 = call float @dx.op.unary.f32(i32 6, float %2106)
  %2278 = fmul fast float %2275, 0x4014E69AA0000000
  %2279 = fmul fast float %2276, 0x40186D5740000000
  %2280 = fmul fast float %2277, 0x4023313A80000000
  %2281 = fsub fast float %2278, %2279
  %2282 = call float @dx.op.binary.f32(i32 35, float %2281, float 0.000000e+00)
  %2283 = fsub fast float %2280, %2279
  %2284 = call float @dx.op.binary.f32(i32 35, float %2283, float 0.000000e+00)
  %2285 = fadd fast float %2284, %2282
  %2286 = call float @dx.op.binary.f32(i32 35, float %2285, float 0x3EB0C6F7A0000000)
  %2287 = call float @dx.op.binary.f32(i32 36, float %2282, float %2284)
  %2288 = fdiv fast float %2287, %2286
  %2289 = fcmp fast oeq float %2286, 0.000000e+00
  %2290 = fadd fast float %2288, 0xBF947AE140000000
  %2291 = fmul fast float %2290, 0x401EC4EC20000000
  %2292 = select i1 %2289, float 0xBFC3B13B00000000, float %2291
  %2293 = call float @dx.op.unary.f32(i32 7, float %2292)
  %2294 = fmul fast float %2293, 2.000000e+00
  %2295 = fsub fast float 3.000000e+00, %2294
  %2296 = fmul fast float %2293, %2293
  %2297 = fmul fast float %2296, %2295
  %2298 = fmul fast float %2273, %2273
  %2299 = fmul fast float %2274, %2274
  %2300 = fadd fast float %2299, %2298
  %2301 = call float @dx.op.unary.f32(i32 24, float %2300)
  %2302 = call float @dx.op.binary.f32(i32 35, float %2301, float 0x3EB0C6F7A0000000)
  %2303 = fdiv fast float %2273, %2302
  %2304 = call float @dx.op.unary.f32(i32 7, float %2303)
  %2305 = fdiv fast float %2274, %2302
  %2306 = call float @dx.op.unary.f32(i32 7, float %2305)
  %2307 = call float @dx.op.unary.f32(i32 6, float %2274)
  %2308 = call float @dx.op.unary.f32(i32 6, float %2273)
  %2309 = call float @dx.op.binary.f32(i32 36, float %2308, float %2307)
  %2310 = call float @dx.op.binary.f32(i32 35, float %2308, float %2307)
  %2311 = call float @dx.op.binary.f32(i32 35, float %2310, float 0x3EB0C6F7A0000000)
  %2312 = fdiv fast float %2309, %2311
  %2313 = call float @dx.op.unary.f32(i32 7, float %2312)
  %2314 = fmul fast float %2304, 2.000000e+00
  %2315 = fmul fast float %2314, %2306
  %2316 = fmul fast float %2315, %2313
  %2317 = call float @dx.op.unary.f32(i32 7, float %2316)
  %2318 = call float @dx.op.binary.f32(i32 35, float %2297, float %2317)
  %2319 = fsub fast float 1.000000e+00, %2318
  %2320 = fadd fast float %2279, %2278
  %2321 = call float @dx.op.binary.f32(i32 35, float %2320, float 0x3EB0C6F7A0000000)
  %2322 = fdiv fast float %2279, %2321
  %2323 = fcmp fast oeq float %2321, 0.000000e+00
  %2324 = call float @dx.op.binary.f32(i32 35, float %2278, float 0x3EB0C6F7A0000000)
  %2325 = fdiv fast float %2282, %2324
  %2326 = call float @dx.op.unary.f32(i32 7, float %2325)
  %2327 = fmul fast float %2322, 4.000000e+00
  %2328 = select i1 %2323, float 0.000000e+00, float %2327
  %2329 = call float @dx.op.unary.f32(i32 7, float %2328)
  %2330 = call float @dx.op.binary.f32(i32 35, float %2280, float 0x3EB0C6F7A0000000)
  %2331 = fdiv fast float %2284, %2330
  %2332 = call float @dx.op.unary.f32(i32 7, float %2331)
  %2333 = fmul fast float %2326, 0x3FBEB851E0000000
  %2334 = fmul fast float %2333, %2329
  %2335 = fmul fast float %2332, 0x3F6EB85200000000
  %2336 = fadd fast float %2335, %2334
  %2337 = fmul fast float %2336, %2319
  %2338 = call float @dx.op.binary.f32(i32 35, float %2233, float 0.000000e+00)
  %2339 = fdiv fast float 1.000000e+00, %2338
  %2340 = fcmp fast oeq float %2338, 0.000000e+00
  %2341 = select i1 %2340, float 0.000000e+00, float %2339
  %2342 = fmul fast float %2341, %2233
  %2343 = fmul fast float %2342, %2263
  %2344 = fmul fast float %2342, %2264
  %2345 = fadd fast float %2343, 0xBFE5439A80000000
  %2346 = fadd fast float %2344, 0xBFA2534680000000
  %2347 = call float @dx.op.dot2.f32(i32 54, float %2345, float %2346, float %2345, float %2346)
  %2348 = call float @dx.op.binary.f32(i32 35, float %2347, float 0x3E7AD7F2A0000000)
  %2349 = call float @dx.op.unary.f32(i32 25, float %2348)
  %2350 = fmul fast float %2349, %2347
  %2351 = call float @dx.op.unary.f32(i32 7, float %2337)
  %2352 = fmul fast float %2350, 0xBFEFF42480000000
  %2353 = fmul fast float %2350, 0xBFAB899D00000000
  %2354 = fsub fast float %2352, %2345
  %2355 = fsub fast float %2353, %2346
  %2356 = fmul fast float %2354, %2351
  %2357 = fmul fast float %2355, %2351
  %2358 = fadd fast float %2356, %2345
  %2359 = fadd fast float %2357, %2346
  %2360 = call float @dx.op.dot2.f32(i32 54, float %2358, float %2359, float %2358, float %2359)
  %2361 = call float @dx.op.binary.f32(i32 35, float %2360, float 0x3E7AD7F2A0000000)
  %2362 = call float @dx.op.unary.f32(i32 25, float %2361)
  %2363 = fmul fast float %2362, %2350
  %2364 = fmul fast float %2358, %2363
  %2365 = fmul fast float %2359, %2363
  %2366 = fadd fast float %2364, 0x3FE5439A80000000
  %2367 = fadd fast float %2365, 0x3FA2534680000000
  %2368 = fsub fast float 0x3FD578CB00000000, %2364
  %2369 = fmul fast float %2366, %2338
  %2370 = fmul fast float %2368, %2338
  %2371 = fmul fast float %2367, %2338
  %2372 = call float @dx.op.binary.f32(i32 35, float %2369, float 0.000000e+00)
  %2373 = call float @dx.op.binary.f32(i32 35, float %2370, float 0.000000e+00)
  %2374 = call float @dx.op.binary.f32(i32 35, float %2371, float 0.000000e+00)
  %2375 = call float @dx.op.binary.f32(i32 35, float %2372, float 0.000000e+00)
  %2376 = call float @dx.op.binary.f32(i32 35, float %2373, float 0.000000e+00)
  %2377 = call float @dx.op.binary.f32(i32 35, float %2374, float 0.000000e+00)
  %2378 = fadd fast float %2376, %2375
  %2379 = call float @dx.op.binary.f32(i32 35, float %2378, float 0.000000e+00)
  %2380 = fdiv fast float 1.000000e+00, %2379
  %2381 = fcmp fast oeq float %2379, 0.000000e+00
  %2382 = select i1 %2381, float 0.000000e+00, float %2380
  %2383 = fcmp fast ogt float %2379, 0x3BC79CA100000000
  br i1 %2383, label %2384, label %2446
; <label>:2384
  %2385 = fmul fast float %2382, %2377
  %2386 = fmul fast float %2382, %2375
  %2387 = fadd fast float %2386, 0xBFE658B440000000
  %2388 = fadd fast float %2385, 0xBF94F7B200000000
  %2389 = call float @dx.op.dot2.f32(i32 54, float %2387, float %2388, float %2387, float %2388)
  %2390 = fcmp fast ugt float %2389, 0x3D06849B80000000
  br i1 %2390, label %2391, label %2446
; <label>:2391
  %2392 = call float @dx.op.dot2.f32(i32 54, float 0xBFA6789E80000000, float 0xBF7BE1A820000000, float %2387, float %2388)
  %2393 = fcmp fast ogt float %2392, 0x3E45798EE0000000
  %2394 = call float @dx.op.dot2.f32(i32 54, float 0xBF800474E0000000, float 0xBF818A00A0000000, float %2387, float %2388)
  %2395 = fcmp fast ogt float %2394, 0x3E45798EE0000000
  %2396 = or i1 %2393, %2395
  %2397 = call float @dx.op.dot2.f32(i32 54, float 0xBF43CAB820000000, float 0xBF8043E540000000, float %2387, float %2388)
  %2398 = fcmp fast ogt float %2397, 0x3E45798EE0000000
  %2399 = or i1 %2396, %2398
  %2400 = call float @dx.op.dot2.f32(i32 54, float 0.000000e+00, float 0xBFB4B19A40000000, float %2387, float %2388)
  %2401 = fcmp fast ogt float %2400, 0x3E45798EE0000000
  %2402 = or i1 %2399, %2401
  %2403 = call float @dx.op.dot2.f32(i32 54, float 0x3FEE83DDE0000000, float 0x3FD3A63740000000, float %2387, float %2388)
  %2404 = fcmp fast ogt float %2403, 0x3E45798EE0000000
  %2405 = or i1 %2402, %2404
  %2406 = call float @dx.op.dot2.f32(i32 54, float 0xBFAF375420000000, float 0x3F9439DE40000000, float %2387, float %2388)
  %2407 = fcmp fast ogt float %2406, 0x3E45798EE0000000
  %2408 = or i1 %2405, %2407
  %2409 = call float @dx.op.dot2.f32(i32 54, float 0xBFBB5D7880000000, float 0x3F70870120000000, float %2387, float %2388)
  %2410 = fcmp fast ogt float %2409, 0x3E45798EE0000000
  %2411 = or i1 %2408, %2410
  br i1 %2411, label %2412, label %2435
; <label>:2412
  %2413 = fdiv fast float 0x3F7AA370A0000000, %2392
  %2414 = select i1 %2393, float %2413, float 0x4415AF1D80000000
  %2415 = call float @dx.op.binary.f32(i32 36, float 0x4415AF1D80000000, float %2414)
  %2416 = fdiv fast float 0x3F512FD880000000, %2394
  %2417 = select i1 %2395, float %2416, float 0x4415AF1D80000000
  %2418 = call float @dx.op.binary.f32(i32 36, float %2415, float %2417)
  %2419 = fdiv fast float 0x3F2B392800000000, %2397
  %2420 = select i1 %2398, float %2419, float 0x4415AF1D80000000
  %2421 = call float @dx.op.binary.f32(i32 36, float %2418, float %2420)
  %2422 = fdiv fast float 0x3F5B1FF300000000, %2400
  %2423 = select i1 %2401, float %2422, float 0x4415AF1D80000000
  %2424 = call float @dx.op.binary.f32(i32 36, float %2421, float %2423)
  %2425 = fdiv fast float 0x3FD02881C0000000, %2403
  %2426 = select i1 %2404, float %2425, float 0x4415AF1D80000000
  %2427 = call float @dx.op.binary.f32(i32 36, float %2424, float %2426)
  %2428 = fdiv fast float 0x3F98C70760000000, %2406
  %2429 = select i1 %2407, float %2428, float 0x4415AF1D80000000
  %2430 = call float @dx.op.binary.f32(i32 36, float %2427, float %2429)
  %2431 = fdiv fast float 0x3F9470F360000000, %2409
  %2432 = select i1 %2410, float %2431, float 0x4415AF1D80000000
  %2433 = call float @dx.op.binary.f32(i32 36, float %2430, float %2432)
  %2434 = call float @dx.op.binary.f32(i32 35, float %2433, float 0.000000e+00)
  br label %2435
; <label>:2435
  %2436 = phi float [ %2434, %2412 ], [ 0x4415AF1D80000000, %2391 ]
  %2437 = call float @dx.op.binary.f32(i32 36, float 1.000000e+00, float %2436)
  %2438 = fmul fast float %2437, %2387
  %2439 = fmul fast float %2437, %2388
  %2440 = fadd fast float %2438, 0x3FE658B440000000
  %2441 = fadd fast float %2439, 0x3F94F7B200000000
  %2442 = fsub fast float 0x3FD34E9780000000, %2438
  %2443 = fmul fast float %2440, %2379
  %2444 = fmul fast float %2442, %2379
  %2445 = fmul fast float %2441, %2379
  br label %2446
; <label>:2446
  %2447 = phi float [ %2443, %2435 ], [ %2375, %2384 ], [ %2375, %2085 ]
  %2448 = phi float [ %2444, %2435 ], [ %2376, %2384 ], [ %2376, %2085 ]
  %2449 = phi float [ %2445, %2435 ], [ %2377, %2384 ], [ 0.000000e+00, %2085 ]
  %2450 = fadd fast float %2448, %2447
  %2451 = call float @dx.op.binary.f32(i32 35, float %2450, float 0.000000e+00)
  %2452 = fdiv fast float 1.000000e+00, %2451
  %2453 = fcmp fast oeq float %2451, 0.000000e+00
  %2454 = select i1 %2453, float 0.000000e+00, float %2452
  %2455 = fcmp fast ogt float %2451, 0x3BC79CA100000000
  br i1 %2455, label %2456, label %2626
; <label>:2456
  %2457 = fmul fast float %2454, %2449
  %2458 = fmul fast float %2454, %2447
  %2459 = fadd fast float %2458, 0xBFE658B440000000
  %2460 = fadd fast float %2457, 0xBF94F7B200000000
  %2461 = call float @dx.op.dot2.f32(i32 54, float %2459, float %2460, float %2459, float %2460)
  %2462 = fcmp fast ugt float %2461, 0x3D06849B80000000
  br i1 %2462, label %2463, label %2626
; <label>:2463
  %2464 = fmul fast float %2459, 0x3F62685EE0000000
  %2465 = fmul fast float %2460, 0x3FD5531480000000
  %2466 = fsub fast float %2465, %2464
  %2467 = call float @dx.op.unary.f32(i32 6, float %2466)
  %2468 = fcmp fast ugt float %2467, 0x3BC79CA100000000
  br i1 %2468, label %2469, label %2482
; <label>:2469
  %2470 = fdiv fast float 0xBF7ADAF680000000, %2466
  %2471 = fmul fast float %2460, 0x3FCC171A00000000
  %2472 = fmul fast float %2459, 0x3F92A26200000000
  %2473 = fadd fast float %2471, %2472
  %2474 = fdiv fast float %2473, %2466
  %2475 = fcmp fast olt float %2470, 0.000000e+00
  %2476 = fcmp fast olt float %2474, 0.000000e+00
  %2477 = or i1 %2475, %2476
  %2478 = fcmp fast ogt float %2474, 1.000000e+00
  %2479 = or i1 %2478, %2477
  %2480 = xor i1 %2479, true
  %2481 = select i1 %2479, float 0.000000e+00, float %2470
  br label %2482
; <label>:2482
  %2483 = phi i1 [ false, %2463 ], [ %2480, %2469 ]
  %2484 = phi float [ 0.000000e+00, %2463 ], [ %2481, %2469 ]
  br i1 %2483, label %2485, label %2487
; <label>:2485
  %2486 = call float @dx.op.binary.f32(i32 36, float 0x47EFFFFFE0000000, float %2484)
  br label %2487
; <label>:2487
  %2488 = phi float [ %2486, %2485 ], [ 0x47EFFFFFE0000000, %2482 ]
  %2489 = phi i32 [ 1, %2485 ], [ 0, %2482 ]
  %2490 = fmul fast float %2459, 0x3FDCC03E20000000
  %2491 = fmul fast float %2460, 0x3FBE05E080000000
  %2492 = fadd fast float %2490, %2491
  %2493 = call float @dx.op.unary.f32(i32 6, float %2492)
  %2494 = fcmp fast ugt float %2493, 0x3BC79CA100000000
  br i1 %2494, label %2495, label %2508
; <label>:2495
  %2496 = fdiv fast float 0xBFAB638C80000000, %2492
  %2497 = fmul fast float %2460, 0x3FBD1E1E00000000
  %2498 = fmul fast float %2459, 0x3F94EF6DE0000000
  %2499 = fsub fast float %2498, %2497
  %2500 = fdiv fast float %2499, %2492
  %2501 = fcmp fast olt float %2496, 0.000000e+00
  %2502 = fcmp fast olt float %2500, 0.000000e+00
  %2503 = or i1 %2501, %2502
  %2504 = fcmp fast ogt float %2500, 1.000000e+00
  %2505 = or i1 %2504, %2503
  %2506 = xor i1 %2505, true
  %2507 = select i1 %2505, float 0.000000e+00, float %2496
  br label %2508
; <label>:2508
  %2509 = phi i1 [ false, %2487 ], [ %2506, %2495 ]
  %2510 = phi float [ 0.000000e+00, %2487 ], [ %2507, %2495 ]
  br i1 %2509, label %2511, label %2513
; <label>:2511
  %2512 = call float @dx.op.binary.f32(i32 36, float %2488, float %2510)
  br label %2513
; <label>:2513
  %2514 = phi float [ %2512, %2511 ], [ %2488, %2508 ]
  %2515 = phi i32 [ 1, %2511 ], [ %2489, %2508 ]
  %2516 = fmul fast float %2459, 0xBFDC9B6D60000000
  %2517 = fmul fast float %2460, 0x3FDCD48CA0000000
  %2518 = fsub fast float %2516, %2517
  %2519 = call float @dx.op.unary.f32(i32 6, float %2518)
  %2520 = fcmp fast ugt float %2519, 0x3BC79CA100000000
  br i1 %2520, label %2521, label %2534
; <label>:2521
  %2522 = fdiv fast float 0xBFB7036B20000000, %2518
  %2523 = fmul fast float %2460, 0xBFCD91FF40000000
  %2524 = fmul fast float %2459, 0x3FDB714740000000
  %2525 = fsub fast float %2523, %2524
  %2526 = fdiv fast float %2525, %2518
  %2527 = fcmp fast olt float %2522, 0.000000e+00
  %2528 = fcmp fast olt float %2526, 0.000000e+00
  %2529 = or i1 %2527, %2528
  %2530 = fcmp fast ogt float %2526, 1.000000e+00
  %2531 = or i1 %2530, %2529
  %2532 = xor i1 %2531, true
  %2533 = select i1 %2531, float 0.000000e+00, float %2522
  br label %2534
; <label>:2534
  %2535 = phi i1 [ false, %2513 ], [ %2532, %2521 ]
  %2536 = phi float [ 0.000000e+00, %2513 ], [ %2533, %2521 ]
  br i1 %2535, label %2537, label %2539
; <label>:2537
  %2538 = call float @dx.op.binary.f32(i32 36, float %2514, float %2536)
  br label %2539
; <label>:2539
  %2540 = phi float [ %2538, %2537 ], [ %2514, %2534 ]
  %2541 = phi i32 [ 1, %2537 ], [ %2515, %2534 ]
  %2542 = icmp ne i32 %2541, 0
  %2543 = icmp eq i32 %2541, 0
  br i1 %2543, label %2546, label %2544
; <label>:2544
  %2545 = call float @dx.op.binary.f32(i32 35, float %2540, float 0.000000e+00)
  br label %2546
; <label>:2546
  %2547 = phi float [ %2545, %2544 ], [ 0.000000e+00, %2539 ]
  %2548 = call float @dx.op.dot2.f32(i32 54, float 0xBFA6789E80000000, float 0xBF7BE1A820000000, float %2459, float %2460)
  %2549 = fcmp fast ogt float %2548, 0x3E45798EE0000000
  %2550 = call float @dx.op.dot2.f32(i32 54, float 0xBF800474E0000000, float 0xBF818A00A0000000, float %2459, float %2460)
  %2551 = fcmp fast ogt float %2550, 0x3E45798EE0000000
  %2552 = or i1 %2549, %2551
  %2553 = call float @dx.op.dot2.f32(i32 54, float 0xBF43CAB820000000, float 0xBF8043E540000000, float %2459, float %2460)
  %2554 = fcmp fast ogt float %2553, 0x3E45798EE0000000
  %2555 = or i1 %2552, %2554
  %2556 = call float @dx.op.dot2.f32(i32 54, float 0.000000e+00, float 0xBFB4B19A40000000, float %2459, float %2460)
  %2557 = fcmp fast ogt float %2556, 0x3E45798EE0000000
  %2558 = or i1 %2555, %2557
  %2559 = call float @dx.op.dot2.f32(i32 54, float 0x3FEE83DDE0000000, float 0x3FD3A63740000000, float %2459, float %2460)
  %2560 = fcmp fast ogt float %2559, 0x3E45798EE0000000
  %2561 = or i1 %2558, %2560
  %2562 = call float @dx.op.dot2.f32(i32 54, float 0xBFAF375420000000, float 0x3F9439DE40000000, float %2459, float %2460)
  %2563 = fcmp fast ogt float %2562, 0x3E45798EE0000000
  %2564 = or i1 %2561, %2563
  %2565 = call float @dx.op.dot2.f32(i32 54, float 0xBFBB5D7880000000, float 0x3F70870120000000, float %2459, float %2460)
  %2566 = fcmp fast ogt float %2565, 0x3E45798EE0000000
  %2567 = or i1 %2564, %2566
  br i1 %2567, label %2568, label %2591
; <label>:2568
  %2569 = fdiv fast float 0x3F7AA370A0000000, %2548
  %2570 = select i1 %2549, float %2569, float 0x4415AF1D80000000
  %2571 = call float @dx.op.binary.f32(i32 36, float 0x4415AF1D80000000, float %2570)
  %2572 = fdiv fast float 0x3F512FD880000000, %2550
  %2573 = select i1 %2551, float %2572, float 0x4415AF1D80000000
  %2574 = call float @dx.op.binary.f32(i32 36, float %2571, float %2573)
  %2575 = fdiv fast float 0x3F2B392800000000, %2553
  %2576 = select i1 %2554, float %2575, float 0x4415AF1D80000000
  %2577 = call float @dx.op.binary.f32(i32 36, float %2574, float %2576)
  %2578 = fdiv fast float 0x3F5B1FF300000000, %2556
  %2579 = select i1 %2557, float %2578, float 0x4415AF1D80000000
  %2580 = call float @dx.op.binary.f32(i32 36, float %2577, float %2579)
  %2581 = fdiv fast float 0x3FD02881C0000000, %2559
  %2582 = select i1 %2560, float %2581, float 0x4415AF1D80000000
  %2583 = call float @dx.op.binary.f32(i32 36, float %2580, float %2582)
  %2584 = fdiv fast float 0x3F98C70760000000, %2562
  %2585 = select i1 %2563, float %2584, float 0x4415AF1D80000000
  %2586 = call float @dx.op.binary.f32(i32 36, float %2583, float %2585)
  %2587 = fdiv fast float 0x3F9470F360000000, %2565
  %2588 = select i1 %2566, float %2587, float 0x4415AF1D80000000
  %2589 = call float @dx.op.binary.f32(i32 36, float %2586, float %2588)
  %2590 = call float @dx.op.binary.f32(i32 35, float %2589, float 0.000000e+00)
  br label %2591
; <label>:2591
  %2592 = phi float [ %2590, %2568 ], [ 0x4415AF1D80000000, %2546 ]
  %2593 = select i1 %2542, float %2547, float %2592
  %2594 = call float @dx.op.unary.f32(i32 7, float %2593)
  %2595 = call float @dx.op.binary.f32(i32 36, float %2593, float %2592)
  %2596 = call float @dx.op.binary.f32(i32 35, float %2595, float 0.000000e+00)
  %2597 = call float @dx.op.binary.f32(i32 35, float %2592, float %2596)
  %2598 = call float @dx.op.binary.f32(i32 35, float %2596, float 0.000000e+00)
  %2599 = call float @dx.op.binary.f32(i32 35, float %2597, float %2598)
  %2600 = fmul fast float %2599, %2599
  %2601 = fmul fast float %2598, %2598
  %2602 = fmul fast float %2600, %2601
  %2603 = fsub fast float %2600, %2601
  %2604 = fadd fast float %2603, %2602
  %2605 = fmul fast float %2599, %2598
  %2606 = call float @dx.op.binary.f32(i32 35, float %2604, float 0x3BC79CA100000000)
  %2607 = call float @dx.op.unary.f32(i32 25, float %2606)
  %2608 = fmul fast float %2605, %2607
  %2609 = call float @dx.op.unary.f32(i32 7, float %2608)
  %2610 = fsub fast float 1.000000e+00, %2594
  %2611 = fsub fast float 0x3FF147AE20000000, %2594
  %2612 = fdiv fast float %2610, %2611
  %2613 = fcmp fast oeq float %2611, 0.000000e+00
  %2614 = select i1 %2613, float 0.000000e+00, float %2612
  %2615 = fsub fast float %2609, %2594
  %2616 = fmul fast float %2614, %2615
  %2617 = fadd fast float %2616, %2594
  %2618 = fmul fast float %2617, %2459
  %2619 = fmul fast float %2617, %2460
  %2620 = fadd fast float %2618, 0x3FE658B440000000
  %2621 = fadd fast float %2619, 0x3F94F7B200000000
  %2622 = fsub fast float 0x3FD34E9780000000, %2618
  %2623 = fmul fast float %2620, %2451
  %2624 = fmul fast float %2622, %2451
  %2625 = fmul fast float %2621, %2451
  br label %2626
; <label>:2626
  %2627 = phi float [ %2623, %2591 ], [ %2447, %2456 ], [ %2447, %2446 ]
  %2628 = phi float [ %2624, %2591 ], [ %2448, %2456 ], [ %2448, %2446 ]
  %2629 = phi float [ %2625, %2591 ], [ %2449, %2456 ], [ 0.000000e+00, %2446 ]
  %2630 = fmul fast float %2628, 0x3FDE166AC0000000
  %2631 = fmul fast float %2629, 0x40066F49E0000000
  %2632 = fmul fast float %2627, 0x3FE0148160000000
  %2633 = call float @dx.op.tertiary.f32(i32 46, float 0xBFF4EE2E00000000, float %2630, float %2632)
  %2634 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD7B768E0000000, float %2631, float %2633)
  %2635 = fmul fast float %2627, 0x3FC58CC660000000
  %2636 = call float @dx.op.tertiary.f32(i32 46, float 0x3FDA9E3560000000, float %2630, float %2635)
  %2637 = call float @dx.op.tertiary.f32(i32 46, float 0xBFA4EA1020000000, float %2631, float %2636)
  %2638 = fmul fast float %2627, 0xBF90F728E0000000
  %2639 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB63B3480000000, float %2630, float %2638)
  %2640 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFDAB7760000000, float %2631, float %2639)
  %2641 = fmul fast float %2634, 0x4009ED81A0000000
  %2642 = call float @dx.op.tertiary.f32(i32 46, float 0xBFF8991F20000000, float %2637, float %2641)
  %2643 = call float @dx.op.tertiary.f32(i32 46, float 0xBFDFE93D20000000, float %2640, float %2642)
  %2644 = fmul fast float %2634, 0xBFEF040B40000000
  %2645 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFE03F680000000, float %2637, float %2644)
  %2646 = call float @dx.op.tertiary.f32(i32 46, float 0x3FA546B460000000, float %2640, float %2645)
  %2647 = fmul fast float %2634, 0x3FAC7B8BC0000000
  %2648 = call float @dx.op.tertiary.f32(i32 46, float 0xBFCA1BEAC0000000, float %2637, float %2647)
  %2649 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF0E95B00000000, float %2640, float %2648)
  br label %3604
; <label>:2650
  %2651 = call float @dx.op.unary.f32(i32 26, float %1841)
  %2652 = extractvalue %dx.types.CBufRet.f32 %28, 1
  %2653 = extractvalue %dx.types.CBufRet.f32 %28, 2
  %2654 = extractvalue %dx.types.CBufRet.f32 %28, 3
  %2655 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %2656 = extractvalue %dx.types.CBufRet.f32 %2655, 0
  %2657 = extractvalue %dx.types.CBufRet.f32 %2655, 1
  %2658 = fadd fast float %2657, -1.000000e+00
  %2659 = fsub fast float -0.000000e+00, %2658
  %2660 = extractvalue %dx.types.CBufRet.f32 %2655, 2
  %2661 = extractvalue %dx.types.CBufRet.f32 %2655, 3
  %2662 = call float @dx.op.unary.f32(i32 7, float %2661)
  %2663 = call float @dx.op.unary.f32(i32 23, float %2662)
  %2664 = fmul fast float %2663, 1.000000e+01
  %2665 = call float @dx.op.unary.f32(i32 21, float %2664)
  %2666 = fmul fast float %2665, 0x3FB99999A0000000
  %2667 = extractvalue %dx.types.CBufRet.f32 %1840, 3
  %2668 = fcmp fast ogt float %2667, 5.000000e-01
  %2669 = extractvalue %dx.types.CBufRet.f32 %1840, 2
  %2670 = call float @dx.op.unary.f32(i32 26, float %2669)
  %2671 = extractvalue %dx.types.CBufRet.f32 %19, 0
  %2672 = fcmp fast une float %2651, 0.000000e+00
  br i1 %2672, label %2673, label %2700, !dx.controlflow.hints !29
; <label>:2673
  %2674 = call float @dx.op.unary.f32(i32 6, float %2651)
  %2675 = fcmp fast oeq float %2674, 1.000000e+00
  %2676 = select i1 %2675, float 0x40019999A0000000, float 0x4003333340000000
  %2677 = fcmp fast ogt float %2651, 0.000000e+00
  %2678 = call float @dx.op.unary.f32(i32 23, float %80)
  br i1 %2677, label %2679, label %2690
; <label>:2679
  %2680 = fdiv fast float 1.000000e+00, %2676
  %2681 = fmul fast float %2680, %2678
  %2682 = call float @dx.op.unary.f32(i32 21, float %2681)
  %2683 = call float @dx.op.tertiary.f32(i32 46, float %2682, float 0x3FEE54EDE0000000, float 0x3FAAB12340000000)
  %2684 = call float @dx.op.unary.f32(i32 23, float %2683)
  %2685 = fmul fast float %2684, 0x4003333340000000
  %2686 = call float @dx.op.unary.f32(i32 21, float %2685)
  %2687 = fmul fast float %2682, 0x3FB3D07220000000
  %2688 = fcmp fast ole float %2682, 0x3FA4B5DCC0000000
  %2689 = select i1 %2688, float %2687, float %2686
  br label %2700
; <label>:2690
  %2691 = fmul fast float %2678, 0x3FDAAAAAA0000000
  %2692 = call float @dx.op.unary.f32(i32 21, float %2691)
  %2693 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF0E147A0000000, float %2692, float 0xBFAC28F5C0000000)
  %2694 = fmul fast float %80, 0x4029D70A40000000
  %2695 = fcmp fast ole float %80, 0x3F69A5C380000000
  %2696 = select i1 %2695, float %2694, float %2693
  %2697 = call float @dx.op.unary.f32(i32 23, float %2696)
  %2698 = fmul fast float %2697, %2676
  %2699 = call float @dx.op.unary.f32(i32 21, float %2698)
  br label %2700
; <label>:2700
  %2701 = phi float [ %80, %2650 ], [ %2689, %2679 ], [ %2699, %2690 ]
  %2702 = call float @dx.op.dot3.f32(i32 55, float %1836, float %1837, float %1838, float 0x3FCB37C140000000, float 0x3FE6E2A960000000, float 0x3FB27B3220000000)
  %2703 = fmul fast float %2702, %29
  %2704 = fcmp fast une float %2652, 1.000000e+00
  br i1 %2704, label %2705, label %2758, !dx.controlflow.hints !30
; <label>:2705
  %2706 = fcmp fast ogt float %2652, 1.000000e+00
  br i1 %2706, label %2707, label %2729, !dx.controlflow.hints !31
; <label>:2707
  %2708 = fcmp fast ogt float %2703, 0x3FC70A3D80000000
  %2709 = fmul fast float %2703, 0x401638E380000000
  %2710 = call float @dx.op.unary.f32(i32 23, float %2709)
  br i1 %2708, label %2711, label %2714
; <label>:2711
  %2712 = fmul fast float %2710, 0x3FD9DEA880000000
  %2713 = call float @dx.op.unary.f32(i32 7, float %2712)
  br label %2714
; <label>:2714
  %2715 = phi float [ %2713, %2711 ], [ 0.000000e+00, %2707 ]
  %2716 = fmul fast float %2715, %2715
  %2717 = fmul fast float %2716, %2715
  %2718 = fmul fast float %2715, 6.000000e+00
  %2719 = fadd fast float %2718, -1.500000e+01
  %2720 = fmul fast float %2719, %2715
  %2721 = fadd fast float %2720, 1.000000e+01
  %2722 = fmul fast float %2710, %2652
  %2723 = call float @dx.op.unary.f32(i32 21, float %2722)
  %2724 = fmul fast float %2723, 0x3FC70A3D80000000
  %2725 = fsub fast float %2724, %2703
  %2726 = fmul fast float %2717, %2725
  %2727 = fmul fast float %2726, %2721
  %2728 = fadd fast float %2727, %2703
  br label %2758
; <label>:2729
  %2730 = fcmp fast olt float %2652, 1.000000e+00
  br i1 %2730, label %2731, label %2758
; <label>:2731
  %2732 = fsub fast float 2.000000e+00, %2652
  %2733 = fmul fast float %2703, 0x401638E380000000
  %2734 = call float @dx.op.unary.f32(i32 23, float %2733)
  %2735 = fmul fast float %2734, %2732
  %2736 = call float @dx.op.unary.f32(i32 21, float %2735)
  %2737 = fmul fast float %2736, 0x3FC70A3D80000000
  %2738 = fcmp fast ogt float %2703, 0x3FC70A3D80000000
  br i1 %2738, label %2739, label %2742
; <label>:2739
  %2740 = fmul fast float %2734, 0x3FD9DEA880000000
  %2741 = call float @dx.op.unary.f32(i32 7, float %2740)
  br label %2742
; <label>:2742
  %2743 = phi float [ %2741, %2739 ], [ 0.000000e+00, %2731 ]
  %2744 = fmul fast float %2743, 6.000000e+00
  %2745 = fadd fast float %2744, -1.500000e+01
  %2746 = fmul fast float %2745, %2743
  %2747 = fadd fast float %2746, 1.000000e+01
  %2748 = fsub fast float %2737, %2703
  %2749 = fmul fast float %2743, %2743
  %2750 = fmul fast float %2749, %2748
  %2751 = fmul fast float %2750, %2743
  %2752 = fmul fast float %2751, %2747
  %2753 = fadd fast float %2752, %2703
  %2754 = fmul fast float %2703, %2703
  %2755 = fdiv fast float %2754, %2753
  %2756 = fcmp fast oeq float %2753, 0.000000e+00
  %2757 = select i1 %2756, float %2703, float %2755
  br label %2758
; <label>:2758
  %2759 = phi float [ %2703, %2700 ], [ %2728, %2714 ], [ %2757, %2742 ], [ %2703, %2729 ]
  %2760 = fcmp oeq float %2653, 1.000000e+00
  br i1 %2760, label %2824, label %2761, !dx.controlflow.hints !32
; <label>:2761
  %2762 = fmul fast float %2759, 0x401638E380000000
  %2763 = call float @dx.op.binary.f32(i32 35, float %2762, float 0.000000e+00)
  %2764 = fmul fast float %2759, 0x3FC70A3D80000000
  %2765 = fdiv fast float %2764, %2763
  %2766 = fcmp fast oeq float %2763, 0.000000e+00
  %2767 = fsub fast float -0.000000e+00, %2765
  %2768 = select i1 %2766, float -0.000000e+00, float %2767
  %2769 = fcmp fast ogt float %2653, 1.000000e+00
  %2770 = call float @dx.op.unary.f32(i32 23, float %2763)
  %2771 = fcmp fast ogt float %2759, 0x3F870A3D80000000
  br i1 %2769, label %2772, label %2796, !dx.controlflow.hints !33
; <label>:2772
  %2773 = fmul fast float %2770, %2653
  %2774 = call float @dx.op.unary.f32(i32 21, float %2773)
  %2775 = fdiv fast float %2764, %2774
  %2776 = fcmp fast oeq float %2774, 0.000000e+00
  %2777 = fadd fast float %2775, 1.000000e+00
  %2778 = select i1 %2776, float 1.000000e+00, float %2777
  br i1 %2771, label %2779, label %2783
; <label>:2779
  %2780 = call float @dx.op.unary.f32(i32 23, float %2762)
  %2781 = fmul fast float %2780, -2.500000e-01
  %2782 = call float @dx.op.unary.f32(i32 7, float %2781)
  br label %2783
; <label>:2783
  %2784 = phi float [ %2782, %2779 ], [ 1.000000e+00, %2772 ]
  %2785 = fmul fast float %2784, 6.000000e+00
  %2786 = fadd fast float %2785, -1.500000e+01
  %2787 = fmul fast float %2786, %2784
  %2788 = fadd fast float %2787, 1.000000e+01
  %2789 = fadd fast float %2768, -1.000000e+00
  %2790 = fadd fast float %2789, %2778
  %2791 = fmul fast float %2790, %2759
  %2792 = fmul fast float %2784, %2784
  %2793 = fmul fast float %2792, %2791
  %2794 = fmul fast float %2793, %2784
  %2795 = fmul fast float %2794, %2788
  br label %2821
; <label>:2796
  %2797 = fsub fast float 2.000000e+00, %2653
  %2798 = fmul fast float %2770, %2797
  %2799 = call float @dx.op.unary.f32(i32 21, float %2798)
  %2800 = fdiv fast float %2764, %2799
  %2801 = fcmp fast oeq float %2799, 0.000000e+00
  %2802 = fsub fast float 1.000000e+00, %2800
  %2803 = select i1 %2801, float 1.000000e+00, float %2802
  br i1 %2771, label %2804, label %2808
; <label>:2804
  %2805 = call float @dx.op.unary.f32(i32 23, float %2762)
  %2806 = fmul fast float %2805, -2.500000e-01
  %2807 = call float @dx.op.unary.f32(i32 7, float %2806)
  br label %2808
; <label>:2808
  %2809 = phi float [ %2807, %2804 ], [ 1.000000e+00, %2796 ]
  %2810 = fmul fast float %2809, 6.000000e+00
  %2811 = fadd fast float %2810, -1.500000e+01
  %2812 = fmul fast float %2811, %2809
  %2813 = fadd fast float %2812, 1.000000e+01
  %2814 = fsub fast float -1.000000e+00, %2768
  %2815 = fadd fast float %2814, %2803
  %2816 = fmul fast float %2815, %2759
  %2817 = fmul fast float %2809, %2809
  %2818 = fmul fast float %2817, %2816
  %2819 = fmul fast float %2818, %2809
  %2820 = fmul fast float %2819, %2813
  br label %2821
; <label>:2821
  %2822 = phi float [ %2795, %2783 ], [ %2820, %2808 ]
  %2823 = fadd fast float %2822, %2759
  br label %2824
; <label>:2824
  %2825 = phi float [ %2759, %2758 ], [ %2823, %2821 ]
  br i1 %2668, label %2826, label %2833, !dx.controlflow.hints !34
; <label>:2826
  %2827 = fcmp fast ogt float %2702, 0.000000e+00
  %2828 = fdiv fast float %2825, %2702
  %2829 = select i1 %2827, float %2828, float 0.000000e+00
  %2830 = fmul fast float %2829, %1836
  %2831 = fmul fast float %2829, %1837
  %2832 = fmul fast float %2829, %1838
  br label %2833
; <label>:2833
  %2834 = phi float [ %2830, %2826 ], [ %1836, %2824 ]
  %2835 = phi float [ %2831, %2826 ], [ %1837, %2824 ]
  %2836 = phi float [ %2832, %2826 ], [ %1838, %2824 ]
  %2837 = fmul fast float %2665, 0x3FD99999A0000000
  %2838 = fadd fast float %2701, %2837
  %2839 = fmul fast float %2838, %2701
  %2840 = call float @dx.op.unary.f32(i32 24, float %2839)
  %2841 = fadd fast float %2840, %2701
  %2842 = fmul fast float %2841, 5.000000e-01
  %2843 = call float @dx.op.unary.f32(i32 23, float %2701)
  %2844 = fmul fast float %2843, 0x4033441340000000
  %2845 = fadd fast float %2844, 1.280000e+02
  %2846 = fdiv fast float %2845, %2842
  %2847 = fadd fast float %2846, 1.000000e+00
  %2848 = fmul fast float %2847, %2842
  %2849 = fdiv fast float %2845, %2848
  %2850 = call float @dx.op.unary.f32(i32 23, float %2849)
  %2851 = fmul fast float %2850, %2654
  %2852 = call float @dx.op.unary.f32(i32 21, float %2851)
  %2853 = fmul fast float %2665, 0x3FB26E97A0000000
  %2854 = fadd fast float %2853, 0x3FA096BBA0000000
  %2855 = call float @dx.op.unary.f32(i32 24, float %2854)
  %2856 = fadd fast float %2855, 0x3FC70A3D80000000
  %2857 = fmul fast float %2856, 5.000000e-01
  %2858 = fdiv fast float 1.000000e+00, %2654
  %2859 = fmul fast float %2857, %2852
  %2860 = fdiv fast float %2859, %2842
  %2861 = call float @dx.op.unary.f32(i32 23, float %2860)
  %2862 = fmul fast float %2861, %2858
  %2863 = call float @dx.op.unary.f32(i32 21, float %2862)
  %2864 = fmul fast float %2841, -5.000000e-01
  %2865 = fmul fast float %2864, %2863
  %2866 = fadd fast float %2863, -1.000000e+00
  %2867 = fdiv fast float %2865, %2866
  %2868 = fdiv fast float 0x3FC70A3D80000000, %2867
  %2869 = fmul fast float %2868, %2842
  %2870 = fadd fast float %2868, %2846
  %2871 = fmul fast float %2870, %2842
  %2872 = fdiv fast float %2845, %2871
  %2873 = call float @dx.op.unary.f32(i32 23, float %2872)
  %2874 = fmul fast float %2873, %2654
  %2875 = call float @dx.op.unary.f32(i32 21, float %2874)
  %2876 = fdiv fast float %2842, %2875
  br i1 %2668, label %2877, label %2917, !dx.controlflow.hints !35
; <label>:2877
  %2878 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2834)
  %2879 = fadd fast float %2869, %2834
  %2880 = fdiv fast float %2878, %2879
  %2881 = call float @dx.op.unary.f32(i32 23, float %2880)
  %2882 = fmul fast float %2881, %2654
  %2883 = call float @dx.op.unary.f32(i32 21, float %2882)
  %2884 = fmul fast float %2883, %2876
  %2885 = fmul fast float %2884, %2884
  %2886 = fadd fast float %2884, %2666
  %2887 = fdiv fast float %2885, %2886
  %2888 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2887)
  %2889 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2835)
  %2890 = fadd fast float %2869, %2835
  %2891 = fdiv fast float %2889, %2890
  %2892 = call float @dx.op.unary.f32(i32 23, float %2891)
  %2893 = fmul fast float %2892, %2654
  %2894 = call float @dx.op.unary.f32(i32 21, float %2893)
  %2895 = fmul fast float %2894, %2876
  %2896 = fmul fast float %2895, %2895
  %2897 = fadd fast float %2895, %2666
  %2898 = fdiv fast float %2896, %2897
  %2899 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2898)
  %2900 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2836)
  %2901 = fadd fast float %2869, %2836
  %2902 = fdiv fast float %2900, %2901
  %2903 = call float @dx.op.unary.f32(i32 23, float %2902)
  %2904 = fmul fast float %2903, %2654
  %2905 = call float @dx.op.unary.f32(i32 21, float %2904)
  %2906 = fmul fast float %2905, %2876
  %2907 = fmul fast float %2906, %2906
  %2908 = fadd fast float %2906, %2666
  %2909 = fdiv fast float %2907, %2908
  %2910 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2909)
  %2911 = call float @dx.op.binary.f32(i32 35, float %2888, float 0.000000e+00)
  %2912 = call float @dx.op.binary.f32(i32 35, float %2899, float 0.000000e+00)
  %2913 = call float @dx.op.binary.f32(i32 35, float %2910, float 0.000000e+00)
  %2914 = call float @dx.op.binary.f32(i32 36, float %2911, float %2701)
  %2915 = call float @dx.op.binary.f32(i32 36, float %2912, float %2701)
  %2916 = call float @dx.op.binary.f32(i32 36, float %2913, float %2701)
  br label %2937
; <label>:2917
  %2918 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2825)
  %2919 = fadd fast float %2869, %2825
  %2920 = fdiv fast float %2918, %2919
  %2921 = call float @dx.op.unary.f32(i32 23, float %2920)
  %2922 = fmul fast float %2921, %2654
  %2923 = call float @dx.op.unary.f32(i32 21, float %2922)
  %2924 = fmul fast float %2923, %2876
  %2925 = fmul fast float %2924, %2924
  %2926 = fadd fast float %2924, %2666
  %2927 = fdiv fast float %2925, %2926
  %2928 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2927)
  %2929 = call float @dx.op.binary.f32(i32 35, float %2928, float 0.000000e+00)
  %2930 = call float @dx.op.binary.f32(i32 36, float %2929, float %2701)
  %2931 = fcmp fast ogt float %2702, 0.000000e+00
  %2932 = fdiv fast float %2930, %2702
  %2933 = select i1 %2931, float %2932, float 0.000000e+00
  %2934 = fmul fast float %2933, %1836
  %2935 = fmul fast float %2933, %1837
  %2936 = fmul fast float %2933, %1838
  br label %2937
; <label>:2937
  %2938 = phi float [ %2914, %2877 ], [ %2934, %2917 ]
  %2939 = phi float [ %2915, %2877 ], [ %2935, %2917 ]
  %2940 = phi float [ %2916, %2877 ], [ %2936, %2917 ]
  %2941 = fcmp fast une float %2660, 0.000000e+00
  %2942 = fcmp fast une float %2656, 1.000000e+00
  %2943 = or i1 %2942, %2941
  %2944 = fcmp fast une float %2671, 0.000000e+00
  %2945 = or i1 %2944, %2943
  %2946 = fcmp une float %2658, -0.000000e+00
  %2947 = or i1 %2946, %2945
  br i1 %2947, label %2948, label %3567
; <label>:2948
  %2949 = fcmp fast oeq float %2670, 1.000000e+00
  br i1 %2944, label %2950, label %3264
; <label>:2950
  br i1 %2949, label %2951, label %3062, !dx.controlflow.hints !36
; <label>:2951
  %2952 = fmul fast float %2938, 0x3FD3600E20000000
  %2953 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE39373E0000000, float %2939, float %2952)
  %2954 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB7218700000000, float %2940, float %2953)
  %2955 = fmul fast float %2938, 0x3FC4BF3BC0000000
  %2956 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE6D85BC0000000, float %2939, float %2955)
  %2957 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBFAB49E0000000, float %2940, float %2956)
  %2958 = fmul fast float %2938, 0x3FA41D4100000000
  %2959 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC1EE7100000000, float %2939, float %2958)
  %2960 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE9FDD780000000, float %2940, float %2959)
  %2961 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2954)
  %2962 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2957)
  %2963 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %2960)
  %2964 = fmul fast float %2961, 0x3F847AE140000000
  %2965 = fmul fast float %2962, 0x3F847AE140000000
  %2966 = fmul fast float %2963, 0x3F847AE140000000
  %2967 = call float @dx.op.unary.f32(i32 23, float %2964)
  %2968 = call float @dx.op.unary.f32(i32 23, float %2965)
  %2969 = call float @dx.op.unary.f32(i32 23, float %2966)
  %2970 = fmul fast float %2967, 0x3FC4640000000000
  %2971 = fmul fast float %2968, 0x3FC4640000000000
  %2972 = fmul fast float %2969, 0x3FC4640000000000
  %2973 = call float @dx.op.unary.f32(i32 21, float %2970)
  %2974 = call float @dx.op.unary.f32(i32 21, float %2971)
  %2975 = call float @dx.op.unary.f32(i32 21, float %2972)
  %2976 = fmul fast float %2973, 0x4032DA0000000000
  %2977 = fmul fast float %2974, 0x4032DA0000000000
  %2978 = fmul fast float %2975, 0x4032DA0000000000
  %2979 = fadd fast float %2976, 8.359375e-01
  %2980 = fadd fast float %2977, 8.359375e-01
  %2981 = fadd fast float %2978, 8.359375e-01
  %2982 = fmul fast float %2973, 1.868750e+01
  %2983 = fmul fast float %2974, 1.868750e+01
  %2984 = fmul fast float %2975, 1.868750e+01
  %2985 = fadd fast float %2982, 1.000000e+00
  %2986 = fadd fast float %2983, 1.000000e+00
  %2987 = fadd fast float %2984, 1.000000e+00
  %2988 = fdiv fast float %2979, %2985
  %2989 = fdiv fast float %2980, %2986
  %2990 = fdiv fast float %2981, %2987
  %2991 = call float @dx.op.unary.f32(i32 23, float %2988)
  %2992 = call float @dx.op.unary.f32(i32 23, float %2989)
  %2993 = call float @dx.op.unary.f32(i32 23, float %2990)
  %2994 = fmul fast float %2991, 7.884375e+01
  %2995 = fmul fast float %2992, 7.884375e+01
  %2996 = fmul fast float %2993, 7.884375e+01
  %2997 = call float @dx.op.unary.f32(i32 21, float %2994)
  %2998 = call float @dx.op.unary.f32(i32 21, float %2995)
  %2999 = call float @dx.op.unary.f32(i32 21, float %2996)
  %3000 = fmul fast float %2997, 5.000000e-01
  %3001 = call float @dx.op.tertiary.f32(i32 46, float 5.000000e-01, float %2998, float %3000)
  %3002 = fmul fast float %2997, 0x3FF9D1B6E0000000
  %3003 = call float @dx.op.tertiary.f32(i32 46, float 0xC00A965080000000, float %2998, float %3002)
  %3004 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFB5AEA60000000, float %2999, float %3003)
  %3005 = fmul fast float %2997, 0x40118322E0000000
  %3006 = call float @dx.op.tertiary.f32(i32 46, float 0xC010FB6EE0000000, float %2998, float %3005)
  %3007 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC0F68000000000, float %2999, float %3006)
  %3008 = fmul fast float %1836, 0x3FD3600E20000000
  %3009 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE39373E0000000, float %1837, float %3008)
  %3010 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB7218700000000, float %1838, float %3009)
  %3011 = fmul fast float %1836, 0x3FC4BF3BC0000000
  %3012 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE6D85BC0000000, float %1837, float %3011)
  %3013 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBFAB49E0000000, float %1838, float %3012)
  %3014 = fmul fast float %1836, 0x3FA41D4100000000
  %3015 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC1EE7100000000, float %1837, float %3014)
  %3016 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE9FDD780000000, float %1838, float %3015)
  %3017 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3010)
  %3018 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3013)
  %3019 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3016)
  %3020 = fmul fast float %3017, 0x3F847AE140000000
  %3021 = fmul fast float %3018, 0x3F847AE140000000
  %3022 = fmul fast float %3019, 0x3F847AE140000000
  %3023 = call float @dx.op.unary.f32(i32 23, float %3020)
  %3024 = call float @dx.op.unary.f32(i32 23, float %3021)
  %3025 = call float @dx.op.unary.f32(i32 23, float %3022)
  %3026 = fmul fast float %3023, 0x3FC4640000000000
  %3027 = fmul fast float %3024, 0x3FC4640000000000
  %3028 = fmul fast float %3025, 0x3FC4640000000000
  %3029 = call float @dx.op.unary.f32(i32 21, float %3026)
  %3030 = call float @dx.op.unary.f32(i32 21, float %3027)
  %3031 = call float @dx.op.unary.f32(i32 21, float %3028)
  %3032 = fmul fast float %3029, 0x4032DA0000000000
  %3033 = fmul fast float %3030, 0x4032DA0000000000
  %3034 = fmul fast float %3031, 0x4032DA0000000000
  %3035 = fadd fast float %3032, 8.359375e-01
  %3036 = fadd fast float %3033, 8.359375e-01
  %3037 = fadd fast float %3034, 8.359375e-01
  %3038 = fmul fast float %3029, 1.868750e+01
  %3039 = fmul fast float %3030, 1.868750e+01
  %3040 = fmul fast float %3031, 1.868750e+01
  %3041 = fadd fast float %3038, 1.000000e+00
  %3042 = fadd fast float %3039, 1.000000e+00
  %3043 = fadd fast float %3040, 1.000000e+00
  %3044 = fdiv fast float %3035, %3041
  %3045 = fdiv fast float %3036, %3042
  %3046 = fdiv fast float %3037, %3043
  %3047 = call float @dx.op.unary.f32(i32 23, float %3044)
  %3048 = call float @dx.op.unary.f32(i32 23, float %3045)
  %3049 = call float @dx.op.unary.f32(i32 23, float %3046)
  %3050 = fmul fast float %3047, 7.884375e+01
  %3051 = fmul fast float %3048, 7.884375e+01
  %3052 = fmul fast float %3049, 7.884375e+01
  %3053 = call float @dx.op.unary.f32(i32 21, float %3050)
  %3054 = call float @dx.op.unary.f32(i32 21, float %3051)
  %3055 = call float @dx.op.unary.f32(i32 21, float %3052)
  %3056 = fmul fast float %3053, 0x3FF9D1B6E0000000
  %3057 = call float @dx.op.tertiary.f32(i32 46, float 0xC00A965080000000, float %3054, float %3056)
  %3058 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFB5AEA60000000, float %3055, float %3057)
  %3059 = fmul fast float %3053, 0x40118322E0000000
  %3060 = call float @dx.op.tertiary.f32(i32 46, float 0xC010FB6EE0000000, float %3054, float %3059)
  %3061 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC0F68000000000, float %3055, float %3060)
  br label %3239
; <label>:3062
  %3063 = fcmp fast oeq float %2670, 2.000000e+00
  br i1 %3063, label %3064, label %3145
; <label>:3064
  %3065 = fmul fast float %2938, 0x3FDA649C60000000
  %3066 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD6E2A960000000, float %2939, float %3065)
  %3067 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC719FEA0000000, float %2940, float %3066)
  %3068 = fmul fast float %2938, 0x3FCB37C140000000
  %3069 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE6E2A960000000, float %2939, float %3068)
  %3070 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB27B3220000000, float %2940, float %3069)
  %3071 = fmul fast float %2938, 0x3F93CB7540000000
  %3072 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBE838CA0000000, float %2939, float %3071)
  %3073 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEE6AC260000000, float %2940, float %3072)
  %3074 = fadd fast float %3070, %3067
  %3075 = fadd fast float %3074, %3073
  %3076 = fdiv fast float %3067, %3075
  %3077 = fdiv fast float %3070, %3075
  %3078 = fcmp fast oeq float %3070, 0.000000e+00
  br i1 %3078, label %3103, label %3079
; <label>:3079
  %3080 = fmul fast float %3076, 0xBFE9160B80000000
  %3081 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD1C2C5E0000000, float %3077, float %3080)
  %3082 = fadd fast float %3081, 0x3FC3B0EAC0000000
  %3083 = fmul fast float %3076, 0x3FE7D947E0000000
  %3084 = call float @dx.op.tertiary.f32(i32 46, float 0xBFCA49C1A0000000, float %3077, float %3083)
  %3085 = fadd fast float %3084, 0xBFC52E6540000000
  %3086 = fmul fast float %3076, 0x3FD465B340000000
  %3087 = call float @dx.op.tertiary.f32(i32 46, float 0x400156E920000000, float %3077, float %3086)
  %3088 = fadd fast float %3087, 0x3FD2A4FF00000000
  %3089 = fdiv fast float %3082, %3088
  %3090 = fdiv fast float %3085, %3088
  %3091 = fmul fast float %3089, 0x3FF65851A0000000
  %3092 = fmul fast float %3090, 0x3FF738EA60000000
  %3093 = call float @dx.op.unary.f32(i32 6, float %3089)
  %3094 = call float @dx.op.unary.f32(i32 6, float %3090)
  %3095 = fadd fast float %3093, 0x3FF7DFF160000000
  %3096 = fadd fast float %3094, 0x3FF865EF40000000
  %3097 = fdiv fast float %3091, %3095
  %3098 = fdiv fast float %3092, %3096
  %3099 = fmul fast float %3097, 0xBFF1FFEF20000000
  %3100 = call float @dx.op.tertiary.f32(i32 46, float 0xBFEF601F60000000, float %3098, float %3099)
  %3101 = fmul fast float %3097, 0x3FFDCFCDA0000000
  %3102 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFF8CB5E0000000, float %3098, float %3101)
  br label %3103
; <label>:3103
  %3104 = phi float [ %3100, %3079 ], [ 0.000000e+00, %3064 ]
  %3105 = phi float [ %3102, %3079 ], [ 0.000000e+00, %3064 ]
  %3106 = phi float [ %3070, %3079 ], [ 0.000000e+00, %3064 ]
  %3107 = fmul fast float %1836, 0x3FDA649C60000000
  %3108 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD6E2A960000000, float %1837, float %3107)
  %3109 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC719FEA0000000, float %1838, float %3108)
  %3110 = fmul fast float %1836, 0x3FCB37C140000000
  %3111 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE6E2A960000000, float %1837, float %3110)
  %3112 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB27B3220000000, float %1838, float %3111)
  %3113 = fmul fast float %1836, 0x3F93CB7540000000
  %3114 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBE838CA0000000, float %1837, float %3113)
  %3115 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEE6AC260000000, float %1838, float %3114)
  %3116 = fadd fast float %3112, %3109
  %3117 = fadd fast float %3116, %3115
  %3118 = fdiv fast float %3109, %3117
  %3119 = fdiv fast float %3112, %3117
  %3120 = fcmp fast oeq float %3112, 0.000000e+00
  br i1 %3120, label %3239, label %3121
; <label>:3121
  %3122 = fmul fast float %3118, 0xBFE9160B80000000
  %3123 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD1C2C5E0000000, float %3119, float %3122)
  %3124 = fadd fast float %3123, 0x3FC3B0EAC0000000
  %3125 = fmul fast float %3118, 0x3FE7D947E0000000
  %3126 = call float @dx.op.tertiary.f32(i32 46, float 0xBFCA49C1A0000000, float %3119, float %3125)
  %3127 = fadd fast float %3126, 0xBFC52E6540000000
  %3128 = fmul fast float %3118, 0x3FD465B340000000
  %3129 = call float @dx.op.tertiary.f32(i32 46, float 0x400156E920000000, float %3119, float %3128)
  %3130 = fadd fast float %3129, 0x3FD2A4FF00000000
  %3131 = fdiv fast float %3124, %3130
  %3132 = fdiv fast float %3127, %3130
  %3133 = fmul fast float %3131, 0x3FF65851A0000000
  %3134 = fmul fast float %3132, 0x3FF738EA60000000
  %3135 = call float @dx.op.unary.f32(i32 6, float %3131)
  %3136 = call float @dx.op.unary.f32(i32 6, float %3132)
  %3137 = fadd fast float %3135, 0x3FF7DFF160000000
  %3138 = fadd fast float %3136, 0x3FF865EF40000000
  %3139 = fdiv fast float %3133, %3137
  %3140 = fdiv fast float %3134, %3138
  %3141 = fmul fast float %3139, 0xBFF1FFEF20000000
  %3142 = call float @dx.op.tertiary.f32(i32 46, float 0xBFEF601F60000000, float %3140, float %3141)
  %3143 = fmul fast float %3139, 0x3FFDCFCDA0000000
  %3144 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFF8CB5E0000000, float %3140, float %3143)
  br label %3239
; <label>:3145
  %3146 = fmul fast float %2938, 0x3FDA61D620000000
  %3147 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE129A2E0000000, float %2939, float %3146)
  %3148 = call float @dx.op.tertiary.f32(i32 46, float 0x3FAA572120000000, float %2940, float %3147)
  %3149 = fmul fast float %2938, 0x3FCB1FA760000000
  %3150 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE5C84A60000000, float %2939, float %3149)
  %3151 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBB7E5E00000000, float %2940, float %3150)
  %3152 = fmul fast float %2938, 0x3FB69AFD80000000
  %3153 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD207AE80000000, float %2939, float %3152)
  %3154 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE428C920000000, float %2940, float %3153)
  %3155 = call float @dx.op.unary.f32(i32 6, float %3148)
  %3156 = call float @dx.op.unary.f32(i32 6, float %3151)
  %3157 = call float @dx.op.unary.f32(i32 6, float %3154)
  %3158 = call float @dx.op.unary.f32(i32 23, float %3155)
  %3159 = call float @dx.op.unary.f32(i32 23, float %3156)
  %3160 = call float @dx.op.unary.f32(i32 23, float %3157)
  %3161 = fmul fast float %3158, 0x3FD5555560000000
  %3162 = fmul fast float %3159, 0x3FD5555560000000
  %3163 = fmul fast float %3160, 0x3FD5555560000000
  %3164 = call float @dx.op.unary.f32(i32 21, float %3161)
  %3165 = call float @dx.op.unary.f32(i32 21, float %3162)
  %3166 = call float @dx.op.unary.f32(i32 21, float %3163)
  %3167 = bitcast float %3148 to i32
  %3168 = bitcast float %3151 to i32
  %3169 = bitcast float %3154 to i32
  %3170 = and i32 %3167, -2147483648
  %3171 = and i32 %3168, -2147483648
  %3172 = and i32 %3169, -2147483648
  %3173 = bitcast float %3164 to i32
  %3174 = bitcast float %3165 to i32
  %3175 = bitcast float %3166 to i32
  %3176 = and i32 %3173, 2147483647
  %3177 = and i32 %3174, 2147483647
  %3178 = and i32 %3175, 2147483647
  %3179 = or i32 %3176, %3170
  %3180 = or i32 %3177, %3171
  %3181 = or i32 %3178, %3172
  %3182 = bitcast i32 %3179 to float
  %3183 = bitcast i32 %3180 to float
  %3184 = bitcast i32 %3181 to float
  %3185 = fmul fast float %3182, 0x3FCAF02A40000000
  %3186 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE9655120000000, float %3183, float %3185)
  %3187 = call float @dx.op.tertiary.f32(i32 46, float 0xBF70ADD9C0000000, float %3184, float %3186)
  %3188 = fmul fast float %3182, 0x3FFFA5E1C0000000
  %3189 = call float @dx.op.tertiary.f32(i32 46, float 0xC0036DC1C0000000, float %3183, float %3188)
  %3190 = call float @dx.op.tertiary.f32(i32 46, float 0x3FDCD68700000000, float %3184, float %3189)
  %3191 = fmul fast float %3182, 0x3F9A869680000000
  %3192 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE90C7760000000, float %3183, float %3191)
  %3193 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE9E0AC00000000, float %3184, float %3192)
  %3194 = fmul fast float %1836, 0x3FDA61D620000000
  %3195 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE129A2E0000000, float %1837, float %3194)
  %3196 = call float @dx.op.tertiary.f32(i32 46, float 0x3FAA572120000000, float %1838, float %3195)
  %3197 = fmul fast float %1836, 0x3FCB1FA760000000
  %3198 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE5C84A60000000, float %1837, float %3197)
  %3199 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBB7E5E00000000, float %1838, float %3198)
  %3200 = fmul fast float %1836, 0x3FB69AFD80000000
  %3201 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD207AE80000000, float %1837, float %3200)
  %3202 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE428C920000000, float %1838, float %3201)
  %3203 = call float @dx.op.unary.f32(i32 6, float %3196)
  %3204 = call float @dx.op.unary.f32(i32 6, float %3199)
  %3205 = call float @dx.op.unary.f32(i32 6, float %3202)
  %3206 = call float @dx.op.unary.f32(i32 23, float %3203)
  %3207 = call float @dx.op.unary.f32(i32 23, float %3204)
  %3208 = call float @dx.op.unary.f32(i32 23, float %3205)
  %3209 = fmul fast float %3206, 0x3FD5555560000000
  %3210 = fmul fast float %3207, 0x3FD5555560000000
  %3211 = fmul fast float %3208, 0x3FD5555560000000
  %3212 = call float @dx.op.unary.f32(i32 21, float %3209)
  %3213 = call float @dx.op.unary.f32(i32 21, float %3210)
  %3214 = call float @dx.op.unary.f32(i32 21, float %3211)
  %3215 = bitcast float %3196 to i32
  %3216 = bitcast float %3199 to i32
  %3217 = bitcast float %3202 to i32
  %3218 = and i32 %3215, -2147483648
  %3219 = and i32 %3216, -2147483648
  %3220 = and i32 %3217, -2147483648
  %3221 = bitcast float %3212 to i32
  %3222 = bitcast float %3213 to i32
  %3223 = bitcast float %3214 to i32
  %3224 = and i32 %3221, 2147483647
  %3225 = and i32 %3222, 2147483647
  %3226 = and i32 %3223, 2147483647
  %3227 = or i32 %3224, %3218
  %3228 = or i32 %3225, %3219
  %3229 = or i32 %3226, %3220
  %3230 = bitcast i32 %3227 to float
  %3231 = bitcast i32 %3228 to float
  %3232 = bitcast i32 %3229 to float
  %3233 = fmul fast float %3230, 0x3FFFA5E1C0000000
  %3234 = call float @dx.op.tertiary.f32(i32 46, float 0xC0036DC1C0000000, float %3231, float %3233)
  %3235 = call float @dx.op.tertiary.f32(i32 46, float 0x3FDCD68700000000, float %3232, float %3234)
  %3236 = fmul fast float %3230, 0x3F9A869680000000
  %3237 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE90C7760000000, float %3231, float %3236)
  %3238 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE9E0AC00000000, float %3232, float %3237)
  br label %3239
; <label>:3239
  %3240 = phi float [ %3001, %2951 ], [ %3187, %3145 ], [ %3106, %3103 ], [ %3106, %3121 ]
  %3241 = phi float [ %3004, %2951 ], [ %3190, %3145 ], [ %3104, %3103 ], [ %3104, %3121 ]
  %3242 = phi float [ %3007, %2951 ], [ %3193, %3145 ], [ %3105, %3103 ], [ %3105, %3121 ]
  %3243 = phi float [ %3058, %2951 ], [ %3235, %3145 ], [ 0.000000e+00, %3103 ], [ %3142, %3121 ]
  %3244 = phi float [ %3061, %2951 ], [ %3238, %3145 ], [ 0.000000e+00, %3103 ], [ %3144, %3121 ]
  %3245 = fmul fast float %3241, %3241
  %3246 = fmul fast float %3242, %3242
  %3247 = fadd fast float %3246, %3245
  %3248 = call float @dx.op.unary.f32(i32 24, float %3247)
  %3249 = fsub fast float %3243, %3241
  %3250 = fsub fast float %3244, %3242
  %3251 = fmul fast float %3249, %2671
  %3252 = fmul fast float %3250, %2671
  %3253 = fadd fast float %3251, %3241
  %3254 = fadd fast float %3252, %3242
  %3255 = fmul fast float %3253, %3253
  %3256 = fmul fast float %3254, %3254
  %3257 = fadd fast float %3256, %3255
  %3258 = call float @dx.op.unary.f32(i32 24, float %3257)
  %3259 = fdiv fast float %3248, %3258
  %3260 = fcmp fast oeq float %3258, 0.000000e+00
  %3261 = select i1 %3260, float 1.000000e+00, float %3259
  %3262 = fmul fast float %3261, %3253
  %3263 = fmul fast float %3261, %3254
  br label %3412
; <label>:3264
  br i1 %2949, label %3265, label %3322, !dx.controlflow.hints !37
; <label>:3265
  %3266 = fmul fast float %2938, 0x3FD3600E20000000
  %3267 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE39373E0000000, float %2939, float %3266)
  %3268 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB7218700000000, float %2940, float %3267)
  %3269 = fmul fast float %2938, 0x3FC4BF3BC0000000
  %3270 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE6D85BC0000000, float %2939, float %3269)
  %3271 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBFAB49E0000000, float %2940, float %3270)
  %3272 = fmul fast float %2938, 0x3FA41D4100000000
  %3273 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC1EE7100000000, float %2939, float %3272)
  %3274 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE9FDD780000000, float %2940, float %3273)
  %3275 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3268)
  %3276 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3271)
  %3277 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3274)
  %3278 = fmul fast float %3275, 0x3F847AE140000000
  %3279 = fmul fast float %3276, 0x3F847AE140000000
  %3280 = fmul fast float %3277, 0x3F847AE140000000
  %3281 = call float @dx.op.unary.f32(i32 23, float %3278)
  %3282 = call float @dx.op.unary.f32(i32 23, float %3279)
  %3283 = call float @dx.op.unary.f32(i32 23, float %3280)
  %3284 = fmul fast float %3281, 0x3FC4640000000000
  %3285 = fmul fast float %3282, 0x3FC4640000000000
  %3286 = fmul fast float %3283, 0x3FC4640000000000
  %3287 = call float @dx.op.unary.f32(i32 21, float %3284)
  %3288 = call float @dx.op.unary.f32(i32 21, float %3285)
  %3289 = call float @dx.op.unary.f32(i32 21, float %3286)
  %3290 = fmul fast float %3287, 0x4032DA0000000000
  %3291 = fmul fast float %3288, 0x4032DA0000000000
  %3292 = fmul fast float %3289, 0x4032DA0000000000
  %3293 = fadd fast float %3290, 8.359375e-01
  %3294 = fadd fast float %3291, 8.359375e-01
  %3295 = fadd fast float %3292, 8.359375e-01
  %3296 = fmul fast float %3287, 1.868750e+01
  %3297 = fmul fast float %3288, 1.868750e+01
  %3298 = fmul fast float %3289, 1.868750e+01
  %3299 = fadd fast float %3296, 1.000000e+00
  %3300 = fadd fast float %3297, 1.000000e+00
  %3301 = fadd fast float %3298, 1.000000e+00
  %3302 = fdiv fast float %3293, %3299
  %3303 = fdiv fast float %3294, %3300
  %3304 = fdiv fast float %3295, %3301
  %3305 = call float @dx.op.unary.f32(i32 23, float %3302)
  %3306 = call float @dx.op.unary.f32(i32 23, float %3303)
  %3307 = call float @dx.op.unary.f32(i32 23, float %3304)
  %3308 = fmul fast float %3305, 7.884375e+01
  %3309 = fmul fast float %3306, 7.884375e+01
  %3310 = fmul fast float %3307, 7.884375e+01
  %3311 = call float @dx.op.unary.f32(i32 21, float %3308)
  %3312 = call float @dx.op.unary.f32(i32 21, float %3309)
  %3313 = call float @dx.op.unary.f32(i32 21, float %3310)
  %3314 = fmul fast float %3311, 5.000000e-01
  %3315 = call float @dx.op.tertiary.f32(i32 46, float 5.000000e-01, float %3312, float %3314)
  %3316 = fmul fast float %3311, 0x3FF9D1B6E0000000
  %3317 = call float @dx.op.tertiary.f32(i32 46, float 0xC00A965080000000, float %3312, float %3316)
  %3318 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFB5AEA60000000, float %3313, float %3317)
  %3319 = fmul fast float %3311, 0x40118322E0000000
  %3320 = call float @dx.op.tertiary.f32(i32 46, float 0xC010FB6EE0000000, float %3312, float %3319)
  %3321 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC0F68000000000, float %3313, float %3320)
  br label %3412
; <label>:3322
  %3323 = fcmp fast oeq float %2670, 2.000000e+00
  br i1 %3323, label %3324, label %3363
; <label>:3324
  %3325 = fmul fast float %2938, 0x3FDA649C60000000
  %3326 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD6E2A960000000, float %2939, float %3325)
  %3327 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC719FEA0000000, float %2940, float %3326)
  %3328 = fmul fast float %2938, 0x3FCB37C140000000
  %3329 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE6E2A960000000, float %2939, float %3328)
  %3330 = call float @dx.op.tertiary.f32(i32 46, float 0x3FB27B3220000000, float %2940, float %3329)
  %3331 = fmul fast float %2938, 0x3F93CB7540000000
  %3332 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBE838CA0000000, float %2939, float %3331)
  %3333 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEE6AC260000000, float %2940, float %3332)
  %3334 = fadd fast float %3330, %3327
  %3335 = fadd fast float %3334, %3333
  %3336 = fdiv fast float %3327, %3335
  %3337 = fdiv fast float %3330, %3335
  %3338 = fcmp fast oeq float %3330, 0.000000e+00
  br i1 %3338, label %3412, label %3339
; <label>:3339
  %3340 = fmul fast float %3336, 0xBFE9160B80000000
  %3341 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD1C2C5E0000000, float %3337, float %3340)
  %3342 = fadd fast float %3341, 0x3FC3B0EAC0000000
  %3343 = fmul fast float %3336, 0x3FE7D947E0000000
  %3344 = call float @dx.op.tertiary.f32(i32 46, float 0xBFCA49C1A0000000, float %3337, float %3343)
  %3345 = fadd fast float %3344, 0xBFC52E6540000000
  %3346 = fmul fast float %3336, 0x3FD465B340000000
  %3347 = call float @dx.op.tertiary.f32(i32 46, float 0x400156E920000000, float %3337, float %3346)
  %3348 = fadd fast float %3347, 0x3FD2A4FF00000000
  %3349 = fdiv fast float %3342, %3348
  %3350 = fdiv fast float %3345, %3348
  %3351 = fmul fast float %3349, 0x3FF65851A0000000
  %3352 = fmul fast float %3350, 0x3FF738EA60000000
  %3353 = call float @dx.op.unary.f32(i32 6, float %3349)
  %3354 = call float @dx.op.unary.f32(i32 6, float %3350)
  %3355 = fadd fast float %3353, 0x3FF7DFF160000000
  %3356 = fadd fast float %3354, 0x3FF865EF40000000
  %3357 = fdiv fast float %3351, %3355
  %3358 = fdiv fast float %3352, %3356
  %3359 = fmul fast float %3357, 0xBFF1FFEF20000000
  %3360 = call float @dx.op.tertiary.f32(i32 46, float 0xBFEF601F60000000, float %3358, float %3359)
  %3361 = fmul fast float %3357, 0x3FFDCFCDA0000000
  %3362 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFF8CB5E0000000, float %3358, float %3361)
  br label %3412
; <label>:3363
  %3364 = fmul fast float %2938, 0x3FDA61D620000000
  %3365 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE129A2E0000000, float %2939, float %3364)
  %3366 = call float @dx.op.tertiary.f32(i32 46, float 0x3FAA572120000000, float %2940, float %3365)
  %3367 = fmul fast float %2938, 0x3FCB1FA760000000
  %3368 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE5C84A60000000, float %2939, float %3367)
  %3369 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBB7E5E00000000, float %2940, float %3368)
  %3370 = fmul fast float %2938, 0x3FB69AFD80000000
  %3371 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD207AE80000000, float %2939, float %3370)
  %3372 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE428C920000000, float %2940, float %3371)
  %3373 = call float @dx.op.unary.f32(i32 6, float %3366)
  %3374 = call float @dx.op.unary.f32(i32 6, float %3369)
  %3375 = call float @dx.op.unary.f32(i32 6, float %3372)
  %3376 = call float @dx.op.unary.f32(i32 23, float %3373)
  %3377 = call float @dx.op.unary.f32(i32 23, float %3374)
  %3378 = call float @dx.op.unary.f32(i32 23, float %3375)
  %3379 = fmul fast float %3376, 0x3FD5555560000000
  %3380 = fmul fast float %3377, 0x3FD5555560000000
  %3381 = fmul fast float %3378, 0x3FD5555560000000
  %3382 = call float @dx.op.unary.f32(i32 21, float %3379)
  %3383 = call float @dx.op.unary.f32(i32 21, float %3380)
  %3384 = call float @dx.op.unary.f32(i32 21, float %3381)
  %3385 = bitcast float %3366 to i32
  %3386 = bitcast float %3369 to i32
  %3387 = bitcast float %3372 to i32
  %3388 = and i32 %3385, -2147483648
  %3389 = and i32 %3386, -2147483648
  %3390 = and i32 %3387, -2147483648
  %3391 = bitcast float %3382 to i32
  %3392 = bitcast float %3383 to i32
  %3393 = bitcast float %3384 to i32
  %3394 = and i32 %3391, 2147483647
  %3395 = and i32 %3392, 2147483647
  %3396 = and i32 %3393, 2147483647
  %3397 = or i32 %3394, %3388
  %3398 = or i32 %3395, %3389
  %3399 = or i32 %3396, %3390
  %3400 = bitcast i32 %3397 to float
  %3401 = bitcast i32 %3398 to float
  %3402 = bitcast i32 %3399 to float
  %3403 = fmul fast float %3400, 0x3FCAF02A40000000
  %3404 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE9655120000000, float %3401, float %3403)
  %3405 = call float @dx.op.tertiary.f32(i32 46, float 0xBF70ADD9C0000000, float %3402, float %3404)
  %3406 = fmul fast float %3400, 0x3FFFA5E1C0000000
  %3407 = call float @dx.op.tertiary.f32(i32 46, float 0xC0036DC1C0000000, float %3401, float %3406)
  %3408 = call float @dx.op.tertiary.f32(i32 46, float 0x3FDCD68700000000, float %3402, float %3407)
  %3409 = fmul fast float %3400, 0x3F9A869680000000
  %3410 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE90C7760000000, float %3401, float %3409)
  %3411 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE9E0AC00000000, float %3402, float %3410)
  br label %3412
; <label>:3412
  %3413 = phi float [ %3240, %3239 ], [ %3315, %3265 ], [ %3405, %3363 ], [ %3330, %3339 ], [ 0.000000e+00, %3324 ]
  %3414 = phi float [ %3262, %3239 ], [ %3318, %3265 ], [ %3408, %3363 ], [ %3360, %3339 ], [ 0.000000e+00, %3324 ]
  %3415 = phi float [ %3263, %3239 ], [ %3321, %3265 ], [ %3411, %3363 ], [ %3362, %3339 ], [ 0.000000e+00, %3324 ]
  br i1 %2941, label %3416, label %3426
; <label>:3416
  %3417 = fsub fast float 1.000000e+00, %2660
  %3418 = fmul fast float %2702, 0x3F847AE140000000
  %3419 = call float @dx.op.unary.f32(i32 23, float %3418)
  %3420 = fmul fast float %3419, %3417
  %3421 = call float @dx.op.unary.f32(i32 21, float %3420)
  %3422 = call float @dx.op.unary.f32(i32 7, float %3421)
  %3423 = fsub fast float 1.000000e+00, %3422
  %3424 = fmul fast float %3423, %3414
  %3425 = fmul fast float %3423, %3415
  br label %3426
; <label>:3426
  %3427 = phi float [ %3424, %3416 ], [ %3414, %3412 ]
  %3428 = phi float [ %3425, %3416 ], [ %3415, %3412 ]
  br i1 %2946, label %3429, label %3443
; <label>:3429
  %3430 = fmul fast float %2702, 0x3F847AE140000000
  %3431 = call float @dx.op.unary.f32(i32 7, float %3430)
  %3432 = call float @dx.op.unary.f32(i32 6, float %2659)
  %3433 = fmul fast float %3432, 1.000000e+02
  %3434 = fsub fast float 1.000000e+00, %3431
  %3435 = call float @dx.op.unary.f32(i32 23, float %3434)
  %3436 = fmul fast float %3433, %3435
  %3437 = call float @dx.op.unary.f32(i32 21, float %3436)
  %3438 = fcmp ogt float %2658, -0.000000e+00
  %3439 = fsub fast float 2.000000e+00, %3437
  %3440 = select i1 %3438, float %3439, float %3437
  %3441 = fmul fast float %3440, %3427
  %3442 = fmul fast float %3440, %3428
  br label %3443
; <label>:3443
  %3444 = phi float [ %3441, %3429 ], [ %3427, %3426 ]
  %3445 = phi float [ %3442, %3429 ], [ %3428, %3426 ]
  %3446 = fmul fast float %3444, %2656
  %3447 = fmul fast float %3445, %2656
  br i1 %2949, label %3448, label %3501, !dx.controlflow.hints !38
; <label>:3448
  %3449 = fmul fast float %3413, 0x3FEFFFFFE0000000
  %3450 = call float @dx.op.tertiary.f32(i32 46, float 0x3F81A044E0000000, float %3446, float %3449)
  %3451 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBC6CB180000000, float %3447, float %3450)
  %3452 = call float @dx.op.tertiary.f32(i32 46, float 0xBF81A044E0000000, float %3446, float %3449)
  %3453 = call float @dx.op.tertiary.f32(i32 46, float 0xBFBC6CB180000000, float %3447, float %3452)
  %3454 = fmul fast float %3413, 0x3FEFFFFF80000000
  %3455 = call float @dx.op.tertiary.f32(i32 46, float 0x3FE1EBE640000000, float %3446, float %3454)
  %3456 = call float @dx.op.tertiary.f32(i32 46, float 0xBFD4853BA0000000, float %3447, float %3455)
  %3457 = call float @dx.op.unary.f32(i32 23, float %3451)
  %3458 = call float @dx.op.unary.f32(i32 23, float %3453)
  %3459 = call float @dx.op.unary.f32(i32 23, float %3456)
  %3460 = fmul fast float %3457, 0x3F89F9B580000000
  %3461 = fmul fast float %3458, 0x3F89F9B580000000
  %3462 = fmul fast float %3459, 0x3F89F9B580000000
  %3463 = call float @dx.op.unary.f32(i32 21, float %3460)
  %3464 = call float @dx.op.unary.f32(i32 21, float %3461)
  %3465 = call float @dx.op.unary.f32(i32 21, float %3462)
  %3466 = fadd fast float %3463, -8.359375e-01
  %3467 = fadd fast float %3464, -8.359375e-01
  %3468 = fadd fast float %3465, -8.359375e-01
  %3469 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3466)
  %3470 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3467)
  %3471 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3468)
  %3472 = fmul fast float %3463, 1.868750e+01
  %3473 = fmul fast float %3464, 1.868750e+01
  %3474 = fmul fast float %3465, 1.868750e+01
  %3475 = fsub fast float 0x4032DA0000000000, %3472
  %3476 = fsub fast float 0x4032DA0000000000, %3473
  %3477 = fsub fast float 0x4032DA0000000000, %3474
  %3478 = fdiv fast float %3469, %3475
  %3479 = fdiv fast float %3470, %3476
  %3480 = fdiv fast float %3471, %3477
  %3481 = call float @dx.op.unary.f32(i32 23, float %3478)
  %3482 = call float @dx.op.unary.f32(i32 23, float %3479)
  %3483 = call float @dx.op.unary.f32(i32 23, float %3480)
  %3484 = fmul fast float %3481, 0x40191C0D60000000
  %3485 = fmul fast float %3482, 0x40191C0D60000000
  %3486 = fmul fast float %3483, 0x40191C0D60000000
  %3487 = call float @dx.op.unary.f32(i32 21, float %3484)
  %3488 = call float @dx.op.unary.f32(i32 21, float %3485)
  %3489 = call float @dx.op.unary.f32(i32 21, float %3486)
  %3490 = fmul fast float %3488, 1.000000e+02
  %3491 = fmul fast float %3489, 1.000000e+02
  %3492 = fmul fast float %3487, 0x40830E32A0000000
  %3493 = call float @dx.op.tertiary.f32(i32 46, float 0xC014FEE480000000, float %3490, float %3492)
  %3494 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBF00C000000000, float %3491, float %3493)
  %3495 = fmul fast float %3487, 0xC0612E13C0000000
  %3496 = call float @dx.op.tertiary.f32(i32 46, float 0x4005040660000000, float %3490, float %3495)
  %3497 = call float @dx.op.tertiary.f32(i32 46, float 0xBFCFA47CA0000000, float %3491, float %3496)
  %3498 = fmul fast float %3487, 0xC017275AE0000000
  %3499 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC97F9100000000, float %3490, float %3498)
  %3500 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF4498380000000, float %3491, float %3499)
  br label %3567
; <label>:3501
  %3502 = fcmp fast oeq float %2670, 2.000000e+00
  br i1 %3502, label %3503, label %3545
; <label>:3503
  %3504 = fmul fast float %3446, 0xC014266C40000000
  %3505 = call float @dx.op.tertiary.f32(i32 46, float 0xC00409F220000000, float %3447, float %3504)
  %3506 = fmul fast float %3446, 0x40130A4520000000
  %3507 = call float @dx.op.tertiary.f32(i32 46, float 0x4006FDFA80000000, float %3447, float %3506)
  %3508 = fmul fast float %3505, 0xBFF7DFF160000000
  %3509 = fmul fast float %3507, 0xBFF865EF40000000
  %3510 = call float @dx.op.unary.f32(i32 6, float %3505)
  %3511 = call float @dx.op.unary.f32(i32 6, float %3507)
  %3512 = fadd fast float %3510, 0xBFF65851A0000000
  %3513 = fadd fast float %3511, 0xBFF738EA60000000
  %3514 = fdiv fast float %3508, %3512
  %3515 = fdiv fast float %3509, %3513
  %3516 = fmul fast float %3514, 0x3FC565E000000000
  %3517 = call float @dx.op.tertiary.f32(i32 46, float 0x3FC2161CA0000000, float %3515, float %3516)
  %3518 = fadd fast float %3517, 0xBF806A5520000000
  %3519 = fmul fast float %3514, 0xBFC352A0A0000000
  %3520 = call float @dx.op.tertiary.f32(i32 46, float 0xBFC3DD1AA0000000, float %3515, float %3519)
  %3521 = fadd fast float %3520, 0xBF814562C0000000
  %3522 = fmul fast float %3514, 0x3FEE169120000000
  %3523 = fadd fast float %3522, 0xBF9A3F6E80000000
  %3524 = fadd fast float %3523, %3515
  %3525 = fdiv fast float %3518, %3524
  %3526 = fcmp fast oeq float %3524, 0.000000e+00
  %3527 = select i1 %3526, float 0.000000e+00, float %3525
  %3528 = fdiv fast float %3521, %3524
  %3529 = select i1 %3526, float 0.000000e+00, float %3528
  %3530 = fsub fast float 1.000000e+00, %3527
  %3531 = fsub fast float %3530, %3529
  %3532 = fdiv fast float %3527, %3529
  %3533 = fdiv fast float %3531, %3529
  %3534 = fmul fast float %3532, %3413
  %3535 = fmul fast float %3533, %3413
  %3536 = fmul fast float %3534, 0x4009ED81A0000000
  %3537 = call float @dx.op.tertiary.f32(i32 46, float 0xBFF8991F20000000, float %3413, float %3536)
  %3538 = call float @dx.op.tertiary.f32(i32 46, float 0xBFDFE93D20000000, float %3535, float %3537)
  %3539 = fmul fast float %3534, 0xBFEF040B40000000
  %3540 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFE03F680000000, float %3413, float %3539)
  %3541 = call float @dx.op.tertiary.f32(i32 46, float 0x3FA546B460000000, float %3535, float %3540)
  %3542 = fmul fast float %3534, 0x3FAC7B8BC0000000
  %3543 = call float @dx.op.tertiary.f32(i32 46, float 0xBFCA1BEAC0000000, float %3413, float %3542)
  %3544 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF0E95B00000000, float %3535, float %3543)
  br label %3567
; <label>:3545
  %3546 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD95D9920000000, float %3446, float %3413)
  %3547 = call float @dx.op.tertiary.f32(i32 46, float 0x3FCB9F7520000000, float %3447, float %3546)
  %3548 = call float @dx.op.tertiary.f32(i32 46, float 0xBFBB061180000000, float %3446, float %3413)
  %3549 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB058BF40000000, float %3447, float %3548)
  %3550 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB6E86F60000000, float %3446, float %3413)
  %3551 = call float @dx.op.tertiary.f32(i32 46, float 0xBFF4A9ECC0000000, float %3447, float %3550)
  %3552 = fmul fast float %3547, %3547
  %3553 = fmul fast float %3549, %3549
  %3554 = fmul fast float %3551, %3551
  %3555 = fmul fast float %3552, %3547
  %3556 = fmul fast float %3553, %3549
  %3557 = fmul fast float %3554, %3551
  %3558 = fmul fast float %3555, 0x40104E9560000000
  %3559 = call float @dx.op.tertiary.f32(i32 46, float 0xC00A763180000000, float %3556, float %3558)
  %3560 = call float @dx.op.tertiary.f32(i32 46, float 0x3FCD906C40000000, float %3557, float %3559)
  %3561 = fmul fast float %3555, 0xBFF44B85A0000000
  %3562 = call float @dx.op.tertiary.f32(i32 46, float 0x4004E0C880000000, float %3556, float %3561)
  %3563 = call float @dx.op.tertiary.f32(i32 46, float 0xBFD5D82D40000000, float %3557, float %3562)
  %3564 = fmul fast float %3555, 0xBF712FEA60000000
  %3565 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE68267C0000000, float %3556, float %3564)
  %3566 = call float @dx.op.tertiary.f32(i32 46, float 0x3FFB5263C0000000, float %3557, float %3565)
  br label %3567
; <label>:3567
  %3568 = phi float [ %3494, %3448 ], [ %3538, %3503 ], [ %3560, %3545 ], [ %2938, %2937 ]
  %3569 = phi float [ %3497, %3448 ], [ %3541, %3503 ], [ %3563, %3545 ], [ %2939, %2937 ]
  %3570 = phi float [ %3500, %3448 ], [ %3544, %3503 ], [ %3566, %3545 ], [ %2940, %2937 ]
  %3571 = fmul fast float %3568, 0x3FE39E7E80000000
  %3572 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD5BABF40000000, float %3569, float %3571)
  %3573 = call float @dx.op.tertiary.f32(i32 46, float 0x3FA8421EA0000000, float %3570, float %3572)
  %3574 = fmul fast float %3568, 0x3FB1F83740000000
  %3575 = call float @dx.op.tertiary.f32(i32 46, float 0x3FED52C560000000, float %3569, float %3574)
  %3576 = call float @dx.op.tertiary.f32(i32 46, float 0x3F8B8CEE60000000, float %3570, float %3575)
  %3577 = fmul fast float %3568, 0x3F951C4100000000
  %3578 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBC0CC3C0000000, float %3569, float %3577)
  %3579 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEBD58580000000, float %3570, float %3578)
  %3580 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3573)
  %3581 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3576)
  %3582 = call float @dx.op.binary.f32(i32 35, float 0.000000e+00, float %3579)
  %3583 = fmul fast float %3580, 0x3FF069C740000000
  %3584 = call float @dx.op.tertiary.f32(i32 46, float 0xBF9488D2E0000000, float %3581, float %3583)
  %3585 = call float @dx.op.tertiary.f32(i32 46, float 0xBF77A3EA80000000, float %3582, float %3584)
  %3586 = fmul fast float %3580, 0xBF624DD000000000
  %3587 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF012C940000000, float %3581, float %3586)
  %3588 = call float @dx.op.tertiary.f32(i32 46, float 0xBF6344C780000000, float %3582, float %3587)
  %3589 = fmul fast float %3580, 0xBF7488E140000000
  %3590 = call float @dx.op.tertiary.f32(i32 46, float 0xBF99E5A400000000, float %3581, float %3589)
  %3591 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF07C1F80000000, float %3582, float %3590)
  %3592 = call float @dx.op.binary.f32(i32 36, float %3585, float %2701)
  %3593 = call float @dx.op.binary.f32(i32 36, float %3588, float %2701)
  %3594 = call float @dx.op.binary.f32(i32 36, float %3591, float %2701)
  %3595 = fmul fast float %3592, 0x3FFA915F00000000
  %3596 = call float @dx.op.tertiary.f32(i32 46, float 0xBFE2CDF4C0000000, float %3593, float %3595)
  %3597 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB2A64B00000000, float %3594, float %3596)
  %3598 = fmul fast float %3592, 0xBFBFE28B00000000
  %3599 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF2205BA0000000, float %3593, float %3598)
  %3600 = call float @dx.op.tertiary.f32(i32 46, float 0xBF81198080000000, float %3594, float %3599)
  %3601 = fmul fast float %3592, 0xBF92961CC0000000
  %3602 = call float @dx.op.tertiary.f32(i32 46, float 0xBFB9BF89C0000000, float %3593, float %3601)
  %3603 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF1E65140000000, float %3594, float %3602)
  br label %3604
; <label>:3604
  %3605 = phi float [ %2643, %2626 ], [ %3597, %3567 ]
  %3606 = phi float [ %2646, %2626 ], [ %3600, %3567 ]
  %3607 = phi float [ %2649, %2626 ], [ %3603, %3567 ]
  %3608 = fcmp fast ogt float %1841, 5.000000e-01
  br i1 %3608, label %3609, label %3663
; <label>:3609
  %3610 = fcmp fast ogt float %1841, 1.500000e+00
  %3611 = select i1 %3610, float 0x4003333340000000, float 0x40019999A0000000
  %3612 = call float @dx.op.unary.f32(i32 6, float %3605)
  %3613 = call float @dx.op.unary.f32(i32 6, float %3606)
  %3614 = call float @dx.op.unary.f32(i32 6, float %3607)
  %3615 = call float @dx.op.unary.f32(i32 23, float %3612)
  %3616 = call float @dx.op.unary.f32(i32 23, float %3613)
  %3617 = call float @dx.op.unary.f32(i32 23, float %3614)
  %3618 = fmul fast float %3615, 0x3FDAAAAAA0000000
  %3619 = fmul fast float %3616, 0x3FDAAAAAA0000000
  %3620 = fmul fast float %3617, 0x3FDAAAAAA0000000
  %3621 = call float @dx.op.unary.f32(i32 21, float %3618)
  %3622 = call float @dx.op.unary.f32(i32 21, float %3619)
  %3623 = call float @dx.op.unary.f32(i32 21, float %3620)
  %3624 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF0E147A0000000, float %3621, float 0xBFAC28F5C0000000)
  %3625 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF0E147A0000000, float %3622, float 0xBFAC28F5C0000000)
  %3626 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF0E147A0000000, float %3623, float 0xBFAC28F5C0000000)
  %3627 = fmul fast float %3612, 0x4029D70A40000000
  %3628 = fmul fast float %3613, 0x4029D70A40000000
  %3629 = fmul fast float %3614, 0x4029D70A40000000
  %3630 = fcmp fast ole float %3612, 0x3F69A5C380000000
  %3631 = fcmp fast ole float %3613, 0x3F69A5C380000000
  %3632 = fcmp fast ole float %3614, 0x3F69A5C380000000
  %3633 = select i1 %3630, float %3627, float %3624
  %3634 = select i1 %3631, float %3628, float %3625
  %3635 = select i1 %3632, float %3629, float %3626
  %3636 = call float @dx.op.unary.f32(i32 23, float %3633)
  %3637 = call float @dx.op.unary.f32(i32 23, float %3634)
  %3638 = call float @dx.op.unary.f32(i32 23, float %3635)
  %3639 = fmul fast float %3636, %3611
  %3640 = fmul fast float %3637, %3611
  %3641 = fmul fast float %3638, %3611
  %3642 = call float @dx.op.unary.f32(i32 21, float %3639)
  %3643 = call float @dx.op.unary.f32(i32 21, float %3640)
  %3644 = call float @dx.op.unary.f32(i32 21, float %3641)
  %3645 = bitcast float %3605 to i32
  %3646 = bitcast float %3606 to i32
  %3647 = bitcast float %3607 to i32
  %3648 = and i32 %3645, -2147483648
  %3649 = and i32 %3646, -2147483648
  %3650 = and i32 %3647, -2147483648
  %3651 = bitcast float %3642 to i32
  %3652 = bitcast float %3643 to i32
  %3653 = bitcast float %3644 to i32
  %3654 = and i32 %3651, 2147483647
  %3655 = and i32 %3652, 2147483647
  %3656 = and i32 %3653, 2147483647
  %3657 = or i32 %3654, %3648
  %3658 = or i32 %3655, %3649
  %3659 = or i32 %3656, %3650
  %3660 = bitcast i32 %3657 to float
  %3661 = bitcast i32 %3658 to float
  %3662 = bitcast i32 %3659 to float
  br label %3663
; <label>:3663
  %3664 = phi float [ %3660, %3609 ], [ %3605, %3604 ]
  %3665 = phi float [ %3661, %3609 ], [ %3606, %3604 ]
  %3666 = phi float [ %3662, %3609 ], [ %3607, %3604 ]
  %3667 = fmul fast float %3664, 0x3FE39E7E80000000
  %3668 = call float @dx.op.tertiary.f32(i32 46, float 0x3FD5BABF40000000, float %3665, float %3667)
  %3669 = call float @dx.op.tertiary.f32(i32 46, float 0x3FA8421EA0000000, float %3666, float %3668)
  %3670 = fmul fast float %3664, 0x3FB1F83740000000
  %3671 = call float @dx.op.tertiary.f32(i32 46, float 0x3FED52C560000000, float %3665, float %3670)
  %3672 = call float @dx.op.tertiary.f32(i32 46, float 0x3F8B8CEE60000000, float %3666, float %3671)
  %3673 = fmul fast float %3664, 0x3F951C4100000000
  %3674 = call float @dx.op.tertiary.f32(i32 46, float 0x3FBC0CC3C0000000, float %3665, float %3673)
  %3675 = call float @dx.op.tertiary.f32(i32 46, float 0x3FEBD58580000000, float %3666, float %3674)
  %3676 = call float @dx.op.binary.f32(i32 35, float %3669, float 0.000000e+00)
  %3677 = call float @dx.op.binary.f32(i32 35, float %3672, float 0.000000e+00)
  %3678 = call float @dx.op.binary.f32(i32 35, float %3675, float 0.000000e+00)
  %3679 = call float @dx.op.binary.f32(i32 36, float %3676, float %81)
  %3680 = call float @dx.op.binary.f32(i32 36, float %3677, float %81)
  %3681 = call float @dx.op.binary.f32(i32 36, float %3678, float %81)
  br label %3871
; <label>:3682
  %3683 = extractvalue %dx.types.CBufRet.f32 %19, 0
  %3684 = call %dx.types.CBufRet.f32 @dx.op.cbufferLoadLegacy.f32(i32 59, %dx.types.Handle %3, i32 2)
  %3685 = extractvalue %dx.types.CBufRet.f32 %3684, 2
  %3686 = call float @dx.op.dot3.f32(i32 55, float %695, float %696, float %697, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %3687 = call float @dx.op.binary.f32(i32 35, float %3686, float 0.000000e+00)
  %3688 = call float @dx.op.binary.f32(i32 35, float %3687, float 0.000000e+00)
  %3689 = fmul fast float %81, 0x3FD6666660000000
  %3690 = call float @dx.op.binary.f32(i32 36, float %3689, float 1.000000e+00)
  %3691 = fcmp fast ugt float %3688, %3690
  br i1 %3691, label %3692, label %3711
; <label>:3692
  %3693 = fsub fast float %81, %3690
  %3694 = call float @dx.op.binary.f32(i32 35, float %3693, float 0x3F1A36E2E0000000)
  %3695 = fmul fast float %81, 2.500000e+00
  %3696 = call float @dx.op.binary.f32(i32 35, float 1.000000e+01, float %3695)
  %3697 = fsub fast float %3688, %3690
  %3698 = fdiv fast float %3697, %3694
  %3699 = fsub fast float %3696, %3690
  %3700 = fdiv fast float %3699, %3694
  %3701 = call float @dx.op.binary.f32(i32 35, float %3700, float 1.500000e+00)
  %3702 = fmul fast float %3701, %3701
  %3703 = fdiv fast float %3698, %3702
  %3704 = fadd fast float %3703, 1.000000e+00
  %3705 = fmul fast float %3704, %3698
  %3706 = fadd fast float %3698, 1.000000e+00
  %3707 = fdiv fast float %3705, %3706
  %3708 = call float @dx.op.binary.f32(i32 36, float %3707, float 1.000000e+00)
  %3709 = fmul fast float %3708, %3694
  %3710 = fadd fast float %3709, %3690
  br label %3711
; <label>:3711
  %3712 = phi float [ %3710, %3692 ], [ %3688, %3682 ]
  %3713 = fcmp fast ogt float %3687, 0x3EB0C6F7A0000000
  br i1 %3713, label %3714, label %3719
; <label>:3714
  %3715 = fdiv fast float %3712, %3687
  %3716 = fmul fast float %3715, %695
  %3717 = fmul fast float %3715, %696
  %3718 = fmul fast float %3715, %697
  br label %3719
; <label>:3719
  %3720 = phi float [ %3716, %3714 ], [ 0.000000e+00, %3711 ]
  %3721 = phi float [ %3717, %3714 ], [ 0.000000e+00, %3711 ]
  %3722 = phi float [ %3718, %3714 ], [ 0.000000e+00, %3711 ]
  %3723 = call float @dx.op.binary.f32(i32 35, float %695, float 0.000000e+00)
  %3724 = fcmp fast ugt float %3723, %3690
  br i1 %3724, label %3725, label %3744
; <label>:3725
  %3726 = fsub fast float %81, %3690
  %3727 = call float @dx.op.binary.f32(i32 35, float %3726, float 0x3F1A36E2E0000000)
  %3728 = fmul fast float %81, 2.500000e+00
  %3729 = call float @dx.op.binary.f32(i32 35, float 1.000000e+01, float %3728)
  %3730 = fsub fast float %3723, %3690
  %3731 = fdiv fast float %3730, %3727
  %3732 = fsub fast float %3729, %3690
  %3733 = fdiv fast float %3732, %3727
  %3734 = call float @dx.op.binary.f32(i32 35, float %3733, float 1.500000e+00)
  %3735 = fmul fast float %3734, %3734
  %3736 = fdiv fast float %3731, %3735
  %3737 = fadd fast float %3736, 1.000000e+00
  %3738 = fmul fast float %3737, %3731
  %3739 = fadd fast float %3731, 1.000000e+00
  %3740 = fdiv fast float %3738, %3739
  %3741 = call float @dx.op.binary.f32(i32 36, float %3740, float 1.000000e+00)
  %3742 = fmul fast float %3741, %3727
  %3743 = fadd fast float %3742, %3690
  br label %3744
; <label>:3744
  %3745 = phi float [ %3743, %3725 ], [ %3723, %3719 ]
  %3746 = call float @dx.op.binary.f32(i32 35, float %696, float 0.000000e+00)
  %3747 = fcmp fast ugt float %3746, %3690
  br i1 %3747, label %3748, label %3767
; <label>:3748
  %3749 = fsub fast float %81, %3690
  %3750 = call float @dx.op.binary.f32(i32 35, float %3749, float 0x3F1A36E2E0000000)
  %3751 = fmul fast float %81, 2.500000e+00
  %3752 = call float @dx.op.binary.f32(i32 35, float 1.000000e+01, float %3751)
  %3753 = fsub fast float %3746, %3690
  %3754 = fdiv fast float %3753, %3750
  %3755 = fsub fast float %3752, %3690
  %3756 = fdiv fast float %3755, %3750
  %3757 = call float @dx.op.binary.f32(i32 35, float %3756, float 1.500000e+00)
  %3758 = fmul fast float %3757, %3757
  %3759 = fdiv fast float %3754, %3758
  %3760 = fadd fast float %3759, 1.000000e+00
  %3761 = fmul fast float %3760, %3754
  %3762 = fadd fast float %3754, 1.000000e+00
  %3763 = fdiv fast float %3761, %3762
  %3764 = call float @dx.op.binary.f32(i32 36, float %3763, float 1.000000e+00)
  %3765 = fmul fast float %3764, %3750
  %3766 = fadd fast float %3765, %3690
  br label %3767
; <label>:3767
  %3768 = phi float [ %3766, %3748 ], [ %3746, %3744 ]
  %3769 = call float @dx.op.binary.f32(i32 35, float %697, float 0.000000e+00)
  %3770 = fcmp fast ugt float %3769, %3690
  br i1 %3770, label %3771, label %3790
; <label>:3771
  %3772 = fsub fast float %81, %3690
  %3773 = call float @dx.op.binary.f32(i32 35, float %3772, float 0x3F1A36E2E0000000)
  %3774 = fmul fast float %81, 2.500000e+00
  %3775 = call float @dx.op.binary.f32(i32 35, float 1.000000e+01, float %3774)
  %3776 = fsub fast float %3769, %3690
  %3777 = fdiv fast float %3776, %3773
  %3778 = fsub fast float %3775, %3690
  %3779 = fdiv fast float %3778, %3773
  %3780 = call float @dx.op.binary.f32(i32 35, float %3779, float 1.500000e+00)
  %3781 = fmul fast float %3780, %3780
  %3782 = fdiv fast float %3777, %3781
  %3783 = fadd fast float %3782, 1.000000e+00
  %3784 = fmul fast float %3783, %3777
  %3785 = fadd fast float %3777, 1.000000e+00
  %3786 = fdiv fast float %3784, %3785
  %3787 = call float @dx.op.binary.f32(i32 36, float %3786, float 1.000000e+00)
  %3788 = fmul fast float %3787, %3773
  %3789 = fadd fast float %3788, %3690
  br label %3790
; <label>:3790
  %3791 = phi float [ %3789, %3771 ], [ %3769, %3767 ]
  %3792 = call float @dx.op.binary.f32(i32 35, float %3721, float %3722)
  %3793 = call float @dx.op.binary.f32(i32 35, float %3720, float %3792)
  %3794 = fcmp fast ogt float %3793, %81
  %3795 = fadd fast float %3712, 0x3EB0C6F7A0000000
  %3796 = fcmp fast ogt float %3793, %3795
  %3797 = and i1 %3794, %3796
  br i1 %3797, label %3798, label %3812
; <label>:3798
  %3799 = fsub fast float %81, %3712
  %3800 = fsub fast float %3793, %3712
  %3801 = fdiv fast float %3799, %3800
  %3802 = call float @dx.op.unary.f32(i32 7, float %3801)
  %3803 = fsub fast float %3720, %3712
  %3804 = fsub fast float %3721, %3712
  %3805 = fsub fast float %3722, %3712
  %3806 = fmul fast float %3802, %3803
  %3807 = fmul fast float %3802, %3804
  %3808 = fmul fast float %3802, %3805
  %3809 = fadd fast float %3806, %3712
  %3810 = fadd fast float %3807, %3712
  %3811 = fadd fast float %3808, %3712
  br label %3812
; <label>:3812
  %3813 = phi float [ %3809, %3798 ], [ %3720, %3790 ]
  %3814 = phi float [ %3810, %3798 ], [ %3721, %3790 ]
  %3815 = phi float [ %3811, %3798 ], [ %3722, %3790 ]
  %3816 = call float @dx.op.binary.f32(i32 35, float %3813, float 0.000000e+00)
  %3817 = call float @dx.op.binary.f32(i32 35, float %3814, float 0.000000e+00)
  %3818 = call float @dx.op.binary.f32(i32 35, float %3815, float 0.000000e+00)
  %3819 = call float @dx.op.binary.f32(i32 36, float %3816, float %81)
  %3820 = call float @dx.op.binary.f32(i32 36, float %3817, float %81)
  %3821 = call float @dx.op.binary.f32(i32 36, float %3818, float %81)
  %3822 = call float @dx.op.binary.f32(i32 35, float %3745, float 0.000000e+00)
  %3823 = call float @dx.op.binary.f32(i32 35, float %3768, float 0.000000e+00)
  %3824 = call float @dx.op.binary.f32(i32 35, float %3791, float 0.000000e+00)
  %3825 = call float @dx.op.binary.f32(i32 36, float %3822, float %81)
  %3826 = call float @dx.op.binary.f32(i32 36, float %3823, float %81)
  %3827 = call float @dx.op.binary.f32(i32 36, float %3824, float %81)
  %3828 = call float @dx.op.unary.f32(i32 7, float %3683)
  %3829 = fsub fast float %3819, %3825
  %3830 = fsub fast float %3820, %3826
  %3831 = fsub fast float %3821, %3827
  %3832 = fmul fast float %3828, %3829
  %3833 = fmul fast float %3828, %3830
  %3834 = fmul fast float %3828, %3831
  %3835 = fadd fast float %3832, %3825
  %3836 = fadd fast float %3833, %3826
  %3837 = fadd fast float %3834, %3827
  %3838 = fcmp fast ogt float %3685, 0x3F50624DE0000000
  %3839 = fcmp fast ogt float %3712, 0x3FC70A3D80000000
  %3840 = and i1 %3838, %3839
  br i1 %3840, label %3841, label %3861
; <label>:3841
  %3842 = call float @dx.op.dot3.f32(i32 55, float %3835, float %3836, float %3837, float 0x3FD16C3200000000, float 0x3FE59213C0000000, float 0x3FAB7D3160000000)
  %3843 = call float @dx.op.binary.f32(i32 35, float %3842, float 0.000000e+00)
  %3844 = fadd fast float %3843, 0xBFC70A3D80000000
  %3845 = fadd fast float %81, 0xBFC70A3D80000000
  %3846 = call float @dx.op.binary.f32(i32 35, float %3845, float 0x3FB99999A0000000)
  %3847 = fdiv fast float %3844, %3846
  %3848 = call float @dx.op.unary.f32(i32 7, float %3847)
  %3849 = fmul fast float %3848, %3848
  %3850 = fmul fast float %3849, %3685
  %3851 = call float @dx.op.unary.f32(i32 7, float %3850)
  %3852 = fsub fast float %3843, %3835
  %3853 = fsub fast float %3843, %3836
  %3854 = fsub fast float %3843, %3837
  %3855 = fmul fast float %3851, %3852
  %3856 = fmul fast float %3851, %3853
  %3857 = fmul fast float %3851, %3854
  %3858 = fadd fast float %3855, %3835
  %3859 = fadd fast float %3856, %3836
  %3860 = fadd fast float %3857, %3837
  br label %3861
; <label>:3861
  %3862 = phi float [ %3858, %3841 ], [ %3835, %3812 ]
  %3863 = phi float [ %3859, %3841 ], [ %3836, %3812 ]
  %3864 = phi float [ %3860, %3841 ], [ %3837, %3812 ]
  %3865 = call float @dx.op.binary.f32(i32 35, float %3862, float 0.000000e+00)
  %3866 = call float @dx.op.binary.f32(i32 35, float %3863, float 0.000000e+00)
  %3867 = call float @dx.op.binary.f32(i32 35, float %3864, float 0.000000e+00)
  %3868 = call float @dx.op.binary.f32(i32 36, float %3865, float %81)
  %3869 = call float @dx.op.binary.f32(i32 36, float %3866, float %81)
  %3870 = call float @dx.op.binary.f32(i32 36, float %3867, float %81)
  br label %3871
; <label>:3871
  %3872 = phi float [ %884, %877 ], [ %1125, %1118 ], [ %1279, %1272 ], [ %3679, %3663 ], [ %3868, %3861 ]
  %3873 = phi float [ %885, %877 ], [ %1126, %1118 ], [ %1280, %1272 ], [ %3680, %3663 ], [ %3869, %3861 ]
  %3874 = phi float [ %886, %877 ], [ %1127, %1118 ], [ %1281, %1272 ], [ %3681, %3663 ], [ %3870, %3861 ]
  %3875 = fmul fast float %3872, %79
  %3876 = fmul fast float %3873, %79
  %3877 = fmul fast float %3874, %79
  %3878 = icmp sgt i32 %27, 9
  br i1 %3878, label %3879, label %3893
; <label>:3879
  %3880 = icmp eq i32 %27, 10
  %3881 = select i1 %3880, float %340, float %485
  %3882 = select i1 %3880, float %346, float %486
  %3883 = select i1 %3880, float %352, float %487
  %3884 = fmul fast float %3881, 1.000000e+02
  %3885 = fmul fast float %3882, 1.000000e+02
  %3886 = fmul fast float %3883, 1.000000e+02
  %3887 = fcmp fast olt float %16, 4.000000e+00
  %3888 = fcmp fast olt float %17, 4.000000e+00
  %3889 = and i1 %3887, %3888
  br i1 %3889, label %3890, label %3893
; <label>:3890
  %3891 = select i1 %3880, float 1.000000e+03, float 0.000000e+00
  %3892 = select i1 %3880, float 0.000000e+00, float 1.000000e+03
  br label %3893
; <label>:3893
  %3894 = phi float [ %331, %321 ], [ %3891, %3890 ], [ %3884, %3879 ], [ %3875, %3871 ], [ %13, %70 ], [ %13, %0 ]
  %3895 = phi float [ %332, %321 ], [ 0.000000e+00, %3890 ], [ %3885, %3879 ], [ %3876, %3871 ], [ %14, %70 ], [ %14, %0 ]
  %3896 = phi float [ %333, %321 ], [ %3892, %3890 ], [ %3886, %3879 ], [ %3877, %3871 ], [ %15, %70 ], [ %15, %0 ]
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 0, float %3894)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 1, float %3895)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 2, float %3896)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 3, float 1.000000e+00)
  ret void
}
