//! Single-threaded allocation comparison after both graphs are built.
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::{alloc::System, hint::black_box};

#[global_allocator]
static HEAP: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

struct Service(u64);
struct Handler<'a>(&'a Service);

impl Handler<'_> {
    fn call(self) -> u64 {
        black_box(self.0).0.wrapping_mul(3)
    }
}

fn measure(call: impl Fn() -> u64) -> stats_alloc::Stats {
    let region = Region::new(HEAP);
    for _ in 0..100_000 {
        assert_eq!(black_box(call()), 21);
    }
    region.change()
}

fn main() {
    let value = Service(black_box(7));
    let direct = || Handler(&value).call();
    let wired = rustra_di::wire! {
        shared { service: Service = Service(black_box(7)); }
        request { handler: Handler<'_> = Handler(&service); }
        => handler.call()
    };
    assert_eq!(direct(), wired());
    let control = Region::new(HEAP);
    black_box(Box::new(7_u64));
    assert!(control.change().allocations > 0);
    for _ in 0..5 {
        let a = measure(direct);
        let b = measure(&wired);
        println!(
            "{} {} {} {} {} {}",
            a.allocations,
            b.allocations,
            a.reallocations,
            b.reallocations,
            a.bytes_allocated,
            b.bytes_allocated
        );
        assert_eq!(a, b);
        assert_eq!(b.allocations + b.reallocations, 0);
    }
}
