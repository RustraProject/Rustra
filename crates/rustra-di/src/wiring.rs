/// Generate ordinary constructor calls. Shared values are made before the request closure.
/// Provider names are unique. Declare dependencies before their consumers.
///
/// ```
/// use rustra_di::wire;
/// let handle = wire! {
///     shared { base: u64 = 10; }
///     request { value: u64 = base + 1; }
///     => value
/// };
/// assert_eq!(handle(), 11);
/// ```
///
/// Missing provider
/// ```compile_fail,E0425
/// use rustra_di::wire;
/// let _ = wire! { shared {} request { count: u32 = absent; } => count };
/// ```
///
/// Cycle
/// ```compile_fail,E0425
/// use rustra_di::wire;
/// let _ = wire! { shared { a: i32 = b; b: i32 = a; } request {} => b };
/// ```
///
/// Ambiguous binding
/// ```compile_fail,E0124
/// use rustra_di::wire;
/// let _ = wire! { shared { a: i32 = 1; a: i32 = 2; } request {} => a };
/// ```
///
/// Capture of a request binding in a singleton
/// ```compile_fail,E0425
/// use rustra_di::wire;
/// let _ = wire! { shared { a: i32 = b; } request { b: i32 = 1; } => a };
/// ```
#[macro_export]
macro_rules! wire {
    (shared { $($s:ident : $st:ty = $se:expr;)* }
     request { $($r:ident : $rt:ty = $re:expr;)* }
     => $result:expr $(,)?) => {{
         const _: () = {
             #[allow(dead_code)]
             struct Bindings { $($s: (),)* $($r: (),)* }
         };
         $(let $s: $st = $se;)*
         move || {
             $(let $r: $rt = $re;)*
             $result
         }
    }};
}
