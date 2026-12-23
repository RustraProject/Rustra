use rustra_di::{Module, Scope::*, key};
use std::sync::{
    Arc, Barrier,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Debug)]
struct A;
struct B;
struct C;

#[test]
fn rejects_missing_cycle_ambiguity_and_captive_requests() {
    let a = key::<A>();
    let b = key::<B>();
    let c = key::<C>();
    for (graph, reason, chain) in [
        (
            Module::new("x").provide(a, Singleton, b, |_| A),
            "missing",
            vec!["A", "B"],
        ),
        (
            Module::new("x")
                .provide(a, Transient, b, |_| A)
                .provide(b, Transient, a, |_| B),
            "cycle",
            vec!["A", "B", "A"],
        ),
        (
            Module::new("x")
                .provide(a, Transient, (), |_| A)
                .provide(a, Transient, (), |_| A),
            "ambiguous",
            vec!["A"],
        ),
        (
            Module::new("x")
                .provide(a, Singleton, b, |_| A)
                .provide(b, Transient, c, |_| B)
                .provide(c, Request, (), |_| C),
            "request",
            vec!["A", "B", "C"],
        ),
    ] {
        let error = graph.build().err().unwrap();
        assert!(error.to_string().contains(reason), "{error}");
        assert!(!error.hint.is_empty());
        assert_eq!(
            error
                .path
                .iter()
                .map(|name| name.rsplit("::").next().unwrap())
                .collect::<Vec<_>>(),
            chain
        );
    }
}

#[test]
fn concurrent_requests_share_exactly_one_singleton() {
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let service = Module::new("test")
        .provide(key::<A>(), Singleton, (), move |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            A
        })
        .build()
        .unwrap();
    let barrier = Barrier::new(12);
    std::thread::scope(|s| {
        let tasks = (0..12)
            .map(|_| {
                s.spawn(|| {
                    let request = service.request();
                    barrier.wait();
                    request.get(key::<A>()).unwrap()
                })
            })
            .collect::<Vec<_>>();
        let instances: Vec<_> = tasks.into_iter().map(|t| t.join().unwrap()).collect();
        assert!(instances.iter().all(|i| Arc::ptr_eq(i, &instances[0])));
    });
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[test]
fn scoped_instances_names_generics_and_overrides() {
    let a = key::<Vec<u32>>().named("primary");
    let other = key::<Vec<u32>>().named("replica");
    let make = || {
        Module::new("data")
            .provide(a, Request, (), |_| vec![1])
            .provide(other, Transient, (), |_| vec![2])
            .include(Module::new("users").provide(
                key::<u32>(),
                Request,
                (a, other, key::<String>().optional()),
                |(a, b, maybe)| {
                    assert!(maybe.is_none());
                    a[0] + b[0]
                },
            ))
    };
    let service = make().build().unwrap();
    let req = service.request();
    assert!(Arc::ptr_eq(&req.get(a).unwrap(), &req.get(a).unwrap()));
    assert!(!Arc::ptr_eq(
        &req.get(a).unwrap(),
        &service.request().get(a).unwrap()
    ));
    assert!(!Arc::ptr_eq(
        &req.get(other).unwrap(),
        &req.get(other).unwrap()
    ));
    let test = make().replace(a, vec![4]).build().unwrap();
    assert_eq!(*test.request().get(key::<u32>()).unwrap(), 6);
    assert_eq!(*req.get(key::<u32>()).unwrap(), 3);
    assert!(
        req.get(key::<Vec<u32>>())
            .unwrap_err()
            .to_string()
            .contains("ambiguous")
    );
    assert!(req.get(key::<String>()).is_err());
}
