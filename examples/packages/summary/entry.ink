module Summary;
import "pkg:counter" as count;

fn preview(n:u32)->count.Count { return count.Count{value:count.clamp(n)}; }
change apply(n:u32)->count.Count reads(count.Current) writes(count.Current) emits(count.changed) {
    return count.add(n);
}
