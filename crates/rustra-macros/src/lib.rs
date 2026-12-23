//! Compile-time adapters for Rustra's explicit APIs.
use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use syn::{Error, Fields, ItemFn, ItemImpl, ItemStruct, LitStr, Result, parse_macro_input};
mod endpoints;
mod entity;

#[proc_macro_derive(Entity, attributes(entity, column))]
pub fn entity(input: TokenStream) -> TokenStream {
    emit(entity::derive(parse_macro_input!(input as ItemStruct)))
}

#[proc_macro_attribute]
pub fn query(args: TokenStream, input: TokenStream) -> TokenStream {
    emit(entity::query(
        parse_macro_input!(args as LitStr),
        parse_macro_input!(input as syn::ForeignItemFn),
    ))
}
mod validation;

#[proc_macro_attribute]
pub fn transactional(args: TokenStream, item: TokenStream) -> TokenStream {
    let mut function = parse_macro_input!(item as ItemFn);
    if !args.is_empty() || function.sig.asyncness.is_none() {
        return Error::new_spanned(function.sig, "expected an async transaction function")
            .to_compile_error()
            .into();
    }
    let Some(syn::FnArg::Typed(first)) = function.sig.inputs.first_mut() else {
        return Error::new_spanned(function.sig, "expected a first transaction argument")
            .to_compile_error()
            .into();
    };
    let arg = first.clone();
    let syn::Pat::Ident(id) = arg.pat.as_ref() else {
        return Error::new_spanned(arg, "use a named transaction")
            .to_compile_error()
            .into();
    };
    let kit = match runtime() {
        Ok(k) => k,
        Err(e) => return e.to_compile_error().into(),
    };
    *first = syn::parse_quote!(__rustra_db: &#kit::postgres::Database);
    let body = &function.block;
    let ty = &arg.ty;
    *function.block = syn::parse_quote!({
        __rustra_db.transaction(::std::default::Default::default(),async move |#id:#ty| #body).await
    });
    quote!(#function).into()
}

#[proc_macro_derive(Validate, attributes(validate))]
pub fn validate(input: TokenStream) -> TokenStream {
    emit(validation::expand(parse_macro_input!(input as ItemStruct)))
}

#[proc_macro_derive(ApiError, attributes(api))]
pub fn api_error(input: TokenStream) -> TokenStream {
    emit(validation::error_enum(parse_macro_input!(
        input as syn::ItemEnum
    )))
}

fn runtime() -> Result<Tokens> {
    use proc_macro_crate::{FoundCrate, crate_name};
    match crate_name("rustra") {
        Ok(FoundCrate::Name(name)) => {
            let id = format_ident!("{name}");
            Ok(quote!(::#id))
        }
        Ok(FoundCrate::Itself) => Ok(quote!(::rustra)),
        Err(e) => Err(Error::new(proc_macro2::Span::call_site(), e.to_string())),
    }
}

fn emit(result: Result<Tokens>) -> TokenStream {
    result.unwrap_or_else(Error::into_compile_error).into()
}

#[proc_macro_attribute]
pub fn main(args: TokenStream, item: TokenStream) -> TokenStream {
    let mut function = parse_macro_input!(item as ItemFn);
    if !args.is_empty()
        || function.sig.asyncness.take().is_none()
        || !function.sig.inputs.is_empty()
    {
        return Error::new_spanned(
            function.sig,
            "expected an async entry point without arguments",
        )
        .to_compile_error()
        .into();
    }
    emit(runtime().map(|kit| {
        let body = &function.block;
        *function.block = syn::parse_quote!({
            #kit::web::tokio::runtime::Builder::new_multi_thread().enable_all()
                .build().expect("cannot initialize the Tokio runtime").block_on(async move #body)
        });
        quote!(#function)
    }))
}

fn constructor(input: &ItemStruct) -> Result<Tokens> {
    let Fields::Named(fields) = &input.fields else {
        return Err(Error::new_spanned(input, "Inject requires named fields"));
    };
    let name = &input.ident;
    let (params, types, bounds) = input.generics.split_for_impl();
    let names: Vec<_> = fields.named.iter().map(|f| &f.ident).collect();
    let values = fields.named.iter().map(|f| &f.ty);
    Ok(quote! {
        impl #params #name #types #bounds {
            pub fn inject(#(#names:#values),*)->Self {Self{#(#names),*}}
        }
    })
}

#[proc_macro_derive(Inject)]
pub fn inject(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemStruct);
    emit(constructor(&input))
}

#[proc_macro_attribute]
pub fn service(args: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemStruct);
    if !args.is_empty() {
        return Error::new_spanned(input, "service takes no arguments")
            .to_compile_error()
            .into();
    }
    emit(constructor(&input).map(|generated| quote!(#input #generated)))
}

#[proc_macro_derive(Configuration, attributes(config))]
pub fn configuration(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemStruct);
    emit(config_impl(input))
}

fn config_impl(input: ItemStruct) -> Result<Tokens> {
    let mut prefix = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("config")) {
        attr.parse_nested_meta(|meta| {
            if !meta.path.is_ident("prefix") || prefix.is_some() {
                return Err(meta.error("expected a single prefix"));
            }
            prefix = Some(meta.value()?.parse::<LitStr>()?);
            Ok(())
        })?;
    }
    let prefix = prefix
        .filter(|p| !p.value().is_empty())
        .ok_or_else(|| Error::new_spanned(&input, "provide #[config(prefix = \"section\")]"))?;
    let kit = runtime()?;
    let name = &input.ident;
    let (params, types, bounds) = input.generics.split_for_impl();
    Ok(quote! {
        impl #params #name #types #bounds {
            pub fn from_settings(settings: &#kit::config::Settings)->::std::result::Result<Self,#kit::config::Error>{
                settings.section(#prefix)
            }
        }
    })
}

#[proc_macro_attribute]
pub fn controller(prefix: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemStruct);
    let prefix = parse_macro_input!(prefix as LitStr);
    let value = prefix.value();
    if !value.starts_with('/') || value.contains(['{', '}', '?', '#']) {
        return Error::new_spanned(prefix, "expected an absolute, static controller prefix")
            .to_compile_error()
            .into();
    }
    let name = &input.ident;
    let (params, types, bounds) = input.generics.split_for_impl();
    let base = value.trim_end_matches('/');
    quote!(#input impl #params #name #types #bounds {pub const PREFIX:&'static str=#base;}).into()
}

#[proc_macro_attribute]
pub fn routes(args: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemImpl);
    if !args.is_empty() {
        return Error::new_spanned(input, "routes takes no arguments")
            .to_compile_error()
            .into();
    }
    emit(endpoints::expand(input))
}
