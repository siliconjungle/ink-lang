// Generated JavaScript keeps no NaN payload or sign. The reference does, so its
// NaNs collapse to the canonical one before a comparison; every other bit counts.
export const canonical=v=>{
 if(!v||typeof v!=='object')return v;if(Array.isArray(v))return v.map(canonical);
 if(Object.hasOwn(v,'F32Bits')&&Object.keys(v).length===1)return {F32Bits:(BigInt(v.F32Bits)&0x7fffffffn)>0x7f800000n?0x7fc00000:v.F32Bits};
 if(Object.hasOwn(v,'F64Bits')&&Object.keys(v).length===1)return {F64Bits:(BigInt(v.F64Bits)&0x7fffffffffffffffn)>0x7ff0000000000000n?'9221120237041090560':v.F64Bits};
 return Object.fromEntries(Object.entries(v).map(([k,x])=>[k,canonical(x)]));
};
