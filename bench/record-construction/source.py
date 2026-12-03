#!/usr/bin/env python3
"""Reconstruct the complete bounded compiler benchmark input."""
import argparse
from pathlib import Path

p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--functions',type=int,required=True)
p.add_argument('-o',type=Path,required=True)
a=p.parse_args()
if a.functions not in [700,1400,2000,2100,2300]:p.error('select a retained complete workload: 700, 1400, 2000, 2100 or the rejecting 2300 control')
a.o.write_text('module wide_record_updates;record Wide{'+''.join(f'f{i}:u32,'for i in range(44))+'}\n'+''.join(f'fn entry{i}(x:Wide)->Wide{{return Wide{{..x,f0:x.f0+1}};}}\n'for i in range(a.functions)))
