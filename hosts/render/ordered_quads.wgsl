// Prefix sums stay on the device. Each of 256 lanes owns a contiguous
// block of visibility words. The final scatter visits only the draw's
// instances and preserves both translucent order and strip winding.
struct DrawStream {
    count:u32, instances:u32, first:u32, base:u32, start:u32, indices:array<u32>,
}
@group(0) @binding(0) var<storage,read> bits:array<u32>;
@group(0) @binding(1) var<storage,read_write> offsets:array<u32>;
@group(0) @binding(2) var<storage,read_write> commands:DrawStream;
var<workgroup> scan:array<u32,256>;

@compute @workgroup_size(256)
fn integrate(@builtin(local_invocation_index) i:u32) {
    let size=arrayLength(&bits);
    let width=(size+255u)/256u;
    let start=i*width;
    let end=min(start+width,size);
    var total=0u;
    for(var j=start;j<end;j+=1u) {
        offsets[j]=total;
        total+=countOneBits(bits[j]);
    }
    scan[i]=total;
    workgroupBarrier();
    for(var delta=1u;delta<256u;delta*=2u) {
        var subtotal=0u;
        if i>=delta {subtotal=scan[i-delta];}
        workgroupBarrier();
        scan[i]+=subtotal;
        workgroupBarrier();
    }
    let prev=scan[i]-total;
    for(var j=start;j<end;j+=1u) {offsets[j]+=prev;}
    if i==255u {
        commands.count=6u*scan[i];
        commands.instances=1u;
        commands.first=0u;
        commands.base=0u;
        commands.start=0u;
    }
}

@compute @workgroup_size(128)
fn scatter(@builtin(global_invocation_id) id:vec3<u32>) {
    let word=id.x>>5u;
    if word>=arrayLength(&bits) {return;}
    let mask=bits[word];
    let bit=1u<<(id.x&31u);
    if (mask&bit)==0u {return;}
    let row=6u*(offsets[word]+countOneBits(mask&(bit-1u)));
    let v=4u*id.x;
    commands.indices[row]=v;
    commands.indices[row+1u]=v+1u;
    commands.indices[row+2u]=v+2u;
    commands.indices[row+3u]=v+2u;
    commands.indices[row+4u]=v+1u;
    commands.indices[row+5u]=v+3u;
}
