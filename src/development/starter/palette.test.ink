module PaletteTests;
import "lib.ink" as palette;

fn test_only_blue()->Bool {
    return palette.shade(42, 15, [0, 0, 3]) == 2;
}

fn test_empty_palette()->Bool {
    return palette.shade(42, 15, []) == 0;
}

fn test_original_draw()->Bool {
    return palette.shade(42, 15, [5, 3, 2]) == 0;
}
