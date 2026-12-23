use super::runtime;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{
    Error, FnArg, GenericArgument, ImplItem, ItemImpl, LitStr, Pat, PathArguments, Result,
    Signature, Type,
};

pub(super) fn expand(mut input: ItemImpl) -> Result<TokenStream> {
    if input.trait_.is_some() {
        return Err(Error::new_spanned(
            input,
            "routes requires an inherent impl",
        ));
    }
    let kit = runtime()?;
    let mut helpers = Vec::new();
    let mut mounts = Vec::new();
    for member in &mut input.items {
        let ImplItem::Fn(method) = member else {
            continue;
        };
        let Some(pos) = method.attrs.iter().position(|a| {
            ["get", "post", "put", "delete", "patch", "head", "options"]
                .iter()
                .any(|k| a.path().is_ident(k))
        }) else {
            continue;
        };
        let attr = method.attrs.remove(pos);
        let verb = format_ident!(
            "{}",
            attr.path().get_ident().unwrap().to_string().to_uppercase()
        );
        let path = attr.parse_args::<LitStr>()?;
        let sig = &method.sig;
        let name = &sig.ident;
        if sig.asyncness.is_none()
            || !sig.generics.params.is_empty()
            || !sig
                .receiver()
                .is_some_and(|r| r.reference.is_some() && r.mutability.is_none())
        {
            return Err(Error::new_spanned(
                sig,
                "expected async fn with &self and concrete extractors",
            ));
        }
        let helper = format_ident!("{}_uri", name);
        let uri = uri_method(sig, &path, &kit)?;
        helpers.push(quote!(pub fn #helper #uri));
        let mut args = Vec::new();
        let mut types = Vec::new();
        for (i, arg) in sig.inputs.iter().skip(1).enumerate() {
            let FnArg::Typed(field) = arg else {
                return Err(Error::new_spanned(arg, "unexpected receiver"));
            };
            args.push(format_ident!("arg_{i}"));
            types.push(&field.ty);
        }
        mounts.push(quote! {
            let target=controller.clone();
            let path=::std::format!("{}{}",Self::PREFIX,#path);
            routes=routes.at(#kit::web::http::Method::#verb,&path,move |#(#args:#types),*| {
                let target=target.clone();
                async move {target.#name(#(#args),*).await}
            })?;
        });
    }
    if mounts.is_empty() {
        return Err(Error::new_spanned(
            input,
            "expected at least one annotated HTTP method",
        ));
    }
    let ty = &input.self_ty;
    let (generics, _, bounds) = input.generics.split_for_impl();
    Ok(quote! {
        #input
        impl #generics #ty #bounds {
            #(#helpers)*
            pub fn routes(self)->::std::result::Result<#kit::web::Routes,#kit::web::RouteError>{
                let controller=::std::sync::Arc::new(self);
                let mut routes=#kit::web::Routes::new();
                #(#mounts)*
                Ok(routes)
            }
        }
    })
}

fn uri_method(sig: &Signature, path: &LitStr, kit: &TokenStream) -> Result<TokenStream> {
    let literal = path.value();
    if !literal.starts_with('/') || literal.contains(['?', '#']) {
        return Err(Error::new_spanned(
            path,
            "expected an absolute path without a query or fragment",
        ));
    }
    let captures: Vec<_> = literal
        .split('/')
        .filter(|p| p.contains(['{', '}']))
        .collect();
    let mut binding = None;
    for arg in &sig.inputs {
        let FnArg::Typed(t) = arg else { continue };
        let Type::Path(ty) = t.ty.as_ref() else {
            continue;
        };
        let Some(segment) = ty.path.segments.last() else {
            continue;
        };
        if segment.ident != "Path" {
            continue;
        }
        let Pat::TupleStruct(pat) = t.pat.as_ref() else {
            return Err(Error::new_spanned(
                t,
                "destructure Path as Path(id): Path<T>",
            ));
        };
        let PathArguments::AngleBracketed(params) = &segment.arguments else {
            return Err(Error::new_spanned(ty, "expected Path<T>"));
        };
        if let (Some(Pat::Ident(id)), Some(GenericArgument::Type(inner))) =
            (pat.elems.first(), params.args.first())
        {
            if binding.is_some() {
                return Err(Error::new_spanned(t, "use one Path binding per method"));
            }
            binding = Some((&id.ident, inner));
        }
    }
    match (captures.as_slice(), binding) {
        ([], None) => {
            Ok(quote! {()->::std::string::String{::std::format!("{}{}",Self::PREFIX,#path)}})
        }
        ([capture], Some((id, ty))) if *capture == format!("{{{id}}}") => {
            Ok(quote! {(value:#ty)->::std::string::String{
                let segment=#kit::web::encode_segment(value);
                ::std::format!("{}{}",Self::PREFIX,#path.replace(#capture,&segment))
            }})
        }
        _ => Err(Error::new_spanned(
            sig,
            "match one /{id} with Path(id): Path<T>, or use explicit routes for complex paths",
        )),
    }
}
