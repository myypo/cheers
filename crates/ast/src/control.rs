use std::hash::{Hash, Hasher};

use base64::Engine;
use proc_macro2::{Ident, Span, TokenStream};
use quote::{ToTokens, quote};
use rustc_hash::FxHasher;
use syn::{
    Expr, LitStr, Local, Pat, PatIdent, Stmt, Token, braced,
    parse::{Parse, ParseStream},
    spanned::Spanned as _,
    token::Brace,
};

use super::{AnyBlock, Generate, Generator, Node, Nodes};
use crate::{
    Attribute, AttributeKind, AttributeName, AttributeValueNode, Context, ElementNode,
    SyntaxStatic,
    generate::{async_key_ident, async_scope_ident},
};

pub(crate) fn for_each_pat_ident(pat: &Pat, f: &mut impl FnMut(&PatIdent)) {
    match pat {
        Pat::Ident(pat) => {
            f(pat);
            if let Some((_, subpat)) = &pat.subpat {
                for_each_pat_ident(subpat, f);
            }
        }
        Pat::Or(pat) => {
            for case in &pat.cases {
                for_each_pat_ident(case, f);
            }
        }
        Pat::Paren(pat) => for_each_pat_ident(&pat.pat, f),
        Pat::Reference(pat) => for_each_pat_ident(&pat.pat, f),
        Pat::Slice(pat) => {
            for elem in &pat.elems {
                for_each_pat_ident(elem, f);
            }
        }
        Pat::Struct(pat) => {
            for field in &pat.fields {
                for_each_pat_ident(&field.pat, f);
            }
        }
        Pat::Tuple(pat) => {
            for elem in &pat.elems {
                for_each_pat_ident(elem, f);
            }
        }
        Pat::TupleStruct(pat) => {
            for elem in &pat.elems {
                for_each_pat_ident(elem, f);
            }
        }
        Pat::Type(pat) => for_each_pat_ident(&pat.pat, f),
        Pat::Const(_)
        | Pat::Lit(_)
        | Pat::Macro(_)
        | Pat::Path(_)
        | Pat::Range(_)
        | Pat::Rest(_)
        | Pat::Verbatim(_)
        | Pat::Wild(_) => {}
        _ => {}
    }
}

fn pat_binding_idents(pat: &Pat) -> Vec<Ident> {
    let mut idents = Vec::new();
    for_each_pat_ident(pat, &mut |pat| idents.push(pat.ident.clone()));
    idents
}

fn cond_binding_idents(cond: &Expr) -> Vec<Ident> {
    fn collect(cond: &Expr, idents: &mut Vec<Ident>) {
        match cond {
            Expr::Let(let_) => idents.append(&mut pat_binding_idents(&let_.pat)),
            Expr::Binary(binary) if matches!(binary.op, syn::BinOp::And(_)) => {
                collect(&binary.left, idents);
                collect(&binary.right, idents);
            }
            _ => {}
        }
    }

    let mut idents = Vec::new();
    collect(cond, &mut idents);
    idents
}

fn element_body_contains_async(body: &crate::ElementBody) -> bool {
    match body {
        crate::ElementBody::Normal { children, .. } => element_nodes_contain_async(&children.0),
        crate::ElementBody::Void { .. } => false,
    }
}

fn element_nodes_contain_async(nodes: &[ElementNode]) -> bool {
    nodes.iter().any(element_node_contains_async)
}

fn element_node_contains_async(node: &ElementNode) -> bool {
    match node {
        ElementNode::Element(element) => element_body_contains_async(&element.body),
        ElementNode::Component(component) => element_body_contains_async(&component.body),
        ElementNode::Control(Control { kind, .. }) => element_control_contains_async(kind),
        ElementNode::Group(group) => element_nodes_contain_async(&group.nodes.0),
        ElementNode::Literal(_) | ElementNode::Expr(_) => false,
    }
}

fn element_control_contains_async(kind: &ControlKind<ElementNode>) -> bool {
    match kind {
        ControlKind::Let(_) => false,
        ControlKind::If(if_) => {
            control_block_contains_async(&if_.then_block)
                || if_
                    .else_branch
                    .as_ref()
                    .is_some_and(|(_, _, branch)| control_if_or_block_contains_async(branch))
        }
        ControlKind::For(for_) => control_block_contains_async(&for_.block),
        ControlKind::While(while_) => control_block_contains_async(&while_.block),
        ControlKind::Match(match_) => match_.arms.iter().any(|arm| match &arm.body {
            MatchNodeArmBody::Block(block) => control_block_contains_async(block),
            MatchNodeArmBody::Node(node) => element_node_contains_async(node),
        }),
        ControlKind::Async(_) => true,
    }
}

fn control_block_contains_async(block: &ControlBlock<ElementNode>) -> bool {
    element_nodes_contain_async(&block.nodes.0)
}

fn control_if_or_block_contains_async(branch: &ControlIfOrBlock<ElementNode>) -> bool {
    match branch {
        ControlIfOrBlock::If(if_) => {
            control_block_contains_async(&if_.then_block)
                || if_
                    .else_branch
                    .as_ref()
                    .is_some_and(|(_, _, branch)| control_if_or_block_contains_async(branch))
        }
        ControlIfOrBlock::Block(block) => control_block_contains_async(block),
    }
}

#[allow(clippy::large_enum_variant)]
pub enum ControlKind<N: Node> {
    Let(Let),
    If(If<N>),
    For(For<N>),
    While(While<N>),
    Match(Match<N>),
    Async(Async),
}

pub struct Control<N: Node> {
    pub at_token: Token![@],
    pub kind: ControlKind<N>,
}

impl<N: Node> SyntaxStatic for Control<N> {
    fn is_static(&self) -> bool {
        false
    }
}

impl<N: Node + Parse> Parse for Control<N> {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let at_token = input.parse::<Token![@]>()?;

        let lookahead = input.lookahead1();

        let kind = if lookahead.peek(Token![let]) {
            input.parse().map(ControlKind::Let)
        } else if lookahead.peek(Token![if]) {
            input.parse().map(ControlKind::If)
        } else if lookahead.peek(Token![for]) {
            input.parse().map(ControlKind::For)
        } else if lookahead.peek(Token![while]) {
            input.parse().map(ControlKind::While)
        } else if lookahead.peek(Token![match]) {
            input.parse().map(ControlKind::Match)
        } else if lookahead.peek(Token![async]) {
            input.parse().map(ControlKind::Async)
        } else {
            Err(lookahead.error())
        }?;

        Ok(Self { at_token, kind })
    }
}

impl<N: Node> Generate for Control<N> {
    const CONTEXT: Context = N::CONTEXT;

    fn generate(&mut self, g: &mut Generator<'_>) {
        match &mut self.kind {
            ControlKind::Let(let_) => g.push(let_),
            ControlKind::If(if_) => g.push(if_),
            ControlKind::For(for_) => g.push(for_),
            ControlKind::While(while_) => g.push(while_),
            ControlKind::Match(match_) => g.push(match_),
            ControlKind::Async(suspense) => g.push(suspense),
        }
    }
}

pub struct Let(pub Local);

impl Parse for Let {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let local = match input.parse()? {
            Stmt::Local(local) => local,
            stmt => return Err(syn::Error::new_spanned(stmt, "expected `let` statement")),
        };

        Ok(Self(local))
    }
}

impl Generate for Let {
    const CONTEXT: Context = Context::Element;

    fn generate(&mut self, g: &mut Generator<'_>) {
        g.push_stmt(&self.0);
        g.declare_local_bindings(pat_binding_idents(&self.0.pat));
    }
}

pub struct ControlBlock<N: Node> {
    pub brace_token: Brace,
    pub nodes: Nodes<N>,
}

impl<N: Node> ControlBlock<N> {
    fn block(&mut self, g: &mut Generator<'_>) -> AnyBlock {
        self.block_with_bindings(g, Vec::new())
    }

    fn block_with_bindings(&mut self, g: &mut Generator<'_>, bindings: Vec<Ident>) -> AnyBlock {
        self.nodes.block(g, self.brace_token, bindings)
    }
}

impl<N: Node + Parse> Parse for ControlBlock<N> {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let content;

        Ok(Self {
            brace_token: braced!(content in input),
            nodes: content.parse()?,
        })
    }
}

pub struct If<N: Node> {
    if_token: Token![if],
    pub cond: Expr,
    pub then_block: ControlBlock<N>,
    pub else_branch: Option<(Token![@], Token![else], Box<ControlIfOrBlock<N>>)>,
}

impl<N: Node> If<N> {
    pub fn if_token(&self) -> &Token![if] {
        &self.if_token
    }
}

impl<N: Node + Parse> Parse for If<N> {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        Ok(Self {
            if_token: input.parse()?,
            cond: input.call(Expr::parse_without_eager_brace)?,
            then_block: input.parse()?,
            else_branch: if input.peek(Token![@]) && input.peek2(Token![else]) {
                Some((input.parse()?, input.parse()?, input.parse()?))
            } else {
                None
            },
        })
    }
}

impl<N: Node> Generate for If<N> {
    const CONTEXT: Context = N::CONTEXT;

    fn generate(&mut self, g: &mut Generator<'_>) {
        fn to_expr<N: Node>(if_: &mut If<N>, g: &mut Generator<'_>) -> TokenStream {
            let if_token = if_.if_token;
            let cond = &if_.cond;
            let then_block = if_
                .then_block
                .block_with_bindings(g, cond_binding_idents(cond));
            let else_branch = if_
                .else_branch
                .as_mut()
                .map(|(_, else_token, if_or_block)| {
                    let else_block = match &mut **if_or_block {
                        ControlIfOrBlock::If(if_) => to_expr(if_, g),
                        ControlIfOrBlock::Block(block) => block.block(g).to_token_stream(),
                    };

                    quote! {
                        #else_token #else_block
                    }
                });

            quote! {
                #if_token #cond
                    #then_block
                #else_branch
            }
        }

        let expr = to_expr(self, g);

        g.push_stmt(expr);
    }
}

#[allow(clippy::large_enum_variant)]
pub enum ControlIfOrBlock<N: Node> {
    If(If<N>),
    Block(ControlBlock<N>),
}

impl<N: Node + Parse> Parse for ControlIfOrBlock<N> {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let lookahead = input.lookahead1();

        if lookahead.peek(Token![if]) {
            input.parse().map(Self::If)
        } else if lookahead.peek(Brace) {
            input.parse().map(Self::Block)
        } else {
            Err(lookahead.error())
        }
    }
}

pub struct For<N: Node> {
    for_token: Token![for],
    pub pat: Pat,
    in_token: Token![in],
    pub expr: Expr,
    pub block: ControlBlock<N>,
}

impl<N: Node + Parse> Parse for For<N> {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        Ok(Self {
            for_token: input.parse()?,
            pat: input.call(Pat::parse_multi_with_leading_vert)?,
            in_token: input.parse()?,
            expr: input.call(Expr::parse_without_eager_brace)?,
            block: input.parse()?,
        })
    }
}

impl<N: Node> Generate for For<N> {
    const CONTEXT: Context = N::CONTEXT;

    fn generate(&mut self, g: &mut Generator<'_>) {
        let for_token = self.for_token;
        let pat = &self.pat;
        let in_token = self.in_token;
        let expr = &self.expr;
        let block = g.with_in_loop(true, |g| {
            self.block.block_with_bindings(g, pat_binding_idents(pat))
        });

        g.push_stmt(quote! {
            #for_token #pat #in_token #expr
                #block
        });
    }
}

pub struct While<N: Node> {
    while_token: Token![while],
    pub cond: Expr,
    pub block: ControlBlock<N>,
}

impl<N: Node + Parse> Parse for While<N> {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        Ok(Self {
            while_token: input.parse()?,
            cond: input.call(Expr::parse_without_eager_brace)?,
            block: input.parse()?,
        })
    }
}

impl<N: Node> Generate for While<N> {
    const CONTEXT: Context = N::CONTEXT;

    fn generate(&mut self, g: &mut Generator<'_>) {
        let while_token = self.while_token;
        let cond = &self.cond;
        let block = g.with_in_loop(true, |g| {
            self.block.block_with_bindings(g, cond_binding_idents(cond))
        });

        g.push_stmt(quote! {
            #while_token #cond
                #block
        });
    }
}

pub struct Match<N: Node> {
    match_token: Token![match],
    pub expr: Expr,
    pub brace_token: Brace,
    pub arms: Vec<MatchNodeArm<N>>,
}

impl<N: Node + Parse> Parse for Match<N> {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let content;

        Ok(Self {
            match_token: input.parse()?,
            expr: input.call(Expr::parse_without_eager_brace)?,
            brace_token: braced!(content in input),
            arms: {
                let mut arms = Vec::new();

                while !content.is_empty() {
                    arms.push(content.parse()?);
                }

                arms
            },
        })
    }
}

impl<N: Node> Generate for Match<N> {
    const CONTEXT: Context = N::CONTEXT;

    fn generate(&mut self, g: &mut Generator<'_>) {
        let arms = self
            .arms
            .iter_mut()
            .map(|arm| {
                let pat = arm.pat.clone();
                let guard = arm
                    .guard
                    .as_ref()
                    .map(|(if_token, guard)| quote!(#if_token #guard));
                let fat_arrow_token = arm.fat_arrow_token;
                let bindings = pat_binding_idents(&pat);
                let block = match &mut arm.body {
                    MatchNodeArmBody::Block(block) => block.block_with_bindings(g, bindings),
                    MatchNodeArmBody::Node(node) => g.block_with(
                        Brace::default(),
                        |g| {
                            g.declare_local_bindings(bindings);
                            g.push(node);
                        },
                        true,
                    ),
                };
                let comma = arm.comma_token;

                quote!(#pat #guard #fat_arrow_token #block #comma)
            })
            .collect::<TokenStream>();

        let match_token = self.match_token;
        let expr = &self.expr;

        let mut stmt = quote!(#match_token #expr);

        self.brace_token
            .surround(&mut stmt, |tokens| tokens.extend(arms));

        g.push_stmt(stmt);
    }
}

pub struct MatchNodeArm<N: Node> {
    pub pat: Pat,
    pub guard: Option<(Token![if], Expr)>,
    fat_arrow_token: Token![=>],
    pub body: MatchNodeArmBody<N>,
    comma_token: Option<Token![,]>,
}

impl<N: Node> MatchNodeArm<N> {
    pub fn fat_arrow_span(&self) -> Span {
        self.fat_arrow_token.span()
    }
}

impl<N: Node + Parse> Parse for MatchNodeArm<N> {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        Ok(Self {
            pat: input.call(Pat::parse_multi_with_leading_vert)?,
            guard: if input.peek(Token![if]) {
                Some((input.parse()?, input.parse()?))
            } else {
                None
            },
            fat_arrow_token: input.parse()?,
            body: input.parse()?,
            comma_token: input.parse()?,
        })
    }
}

pub enum MatchNodeArmBody<N: Node> {
    Block(ControlBlock<N>),
    Node(N),
}

impl<N: Node + Parse> Parse for MatchNodeArmBody<N> {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        if input.peek(Brace) {
            input.parse().map(Self::Block)
        } else {
            input.parse().map(Self::Node)
        }
    }
}

pub struct Async {
    pub async_token: Token![async],
    pub async_block: ControlBlock<ElementNode>,
    pub else_at_token: Token![@],
    pub else_token: Token![else],
    pub else_block: ControlBlock<ElementNode>,
    else_block_elem_idx: usize,
}

impl Parse for Async {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let async_token = input.parse::<Token![async]>()?;
        let async_block = input.parse()?;
        let else_at_token = input.parse::<Token![@]>()?;
        let else_token = input.parse::<Token![else]>()?;
        let else_block: ControlBlock<ElementNode> = input.parse()?;
        let else_block_elem_idx = async_fallback_element_idx(&else_block)?;

        Ok(Self {
            async_token,
            async_block,
            else_at_token,
            else_token,
            else_block,
            else_block_elem_idx,
        })
    }
}

fn is_let(node: &ElementNode) -> bool {
    matches!(
        node,
        ElementNode::Control(Control {
            kind: ControlKind::Let(_),
            ..
        })
    )
}

pub(crate) fn element_node_span(node: &ElementNode) -> Span {
    match node {
        ElementNode::Element(element) => element.name.span(),
        ElementNode::Component(component) => component.name.span(),
        ElementNode::Literal(literal) => literal.span(),
        ElementNode::Control(control) => control.at_token.span,
        ElementNode::Expr(expr) => expr.paren_token.span.join(),
        ElementNode::Group(group) => group.brace_token.span.join(),
    }
}

/// Finds the one element of an `@async` fallback, which the streamed content replaces.
///
/// Anything else rendered beside that element would stay on the page after the content arrives,
/// so `@let` is the only other node allowed.
fn async_fallback_element_idx(else_block: &ControlBlock<ElementNode>) -> syn::Result<usize> {
    let mut rendered = else_block
        .nodes
        .0
        .iter()
        .enumerate()
        .filter(|(_, node)| !is_let(node));
    let offending_span = match (rendered.next(), rendered.next()) {
        (Some((idx, ElementNode::Element(_))), None) => return Ok(idx),
        (Some((_, ElementNode::Element(_))), Some((_, node))) | (Some((_, node)), _) => {
            element_node_span(node)
        }
        (None, _) => else_block.brace_token.span.join(),
    };
    Err(syn::Error::new(
        offending_span,
        "the `@else` block of `@async` must render exactly one HTML element, which the streamed \
         content replaces; wrap other content in it, as in \
         `@else { div class=\"slot\" { Spinner; } }`",
    ))
}

fn async_buffer_ident() -> Ident {
    Ident::new("__cheers_async_buffer", Span::mixed_site())
}

fn stream_template_start() -> TokenStream {
    let key_ident = async_key_ident();
    let async_buffer_ident = async_buffer_ident();
    quote! {
        // XSS SAFETY: the key is computed by us
        #key_ident.write_template_start(#async_buffer_ident.dangerously_get_string());
    }
}

fn stream_script() -> TokenStream {
    let key_ident = async_key_ident();
    let async_buffer_ident = async_buffer_ident();
    quote! {
        // XSS SAFETY: the key is computed by us
        #key_ident.write_script(#async_buffer_ident.dangerously_get_string());
    }
}

fn static_async_key_expr(key: &str) -> TokenStream {
    let template_start = format!("<template data-ssr=\"{key}-t\">");
    let script = format!("</template><script data-ssr=\"{key}-s\">__ssrStream('{key}')</script>");

    quote! {
        &::cheers::__internal::async_streams::StaticAsyncKey {
            key: #key,
            template_start: #template_start,
            script: #script,
        }
    }
}

impl Async {
    fn stream_tokens_expr(async_token: Token![async], content_code: &TokenStream) -> TokenStream {
        let marker_ident = ElementNode::CONTEXT.marker_type();
        let buffer_ident = Generator::buffer_ident();
        let async_buffer_ident = async_buffer_ident();
        let template_start = stream_template_start();
        let stream_script = stream_script();

        quote! {
            ::cheers::__internal::futures::stream::once(#async_token move {
                let mut #async_buffer_ident = ::cheers::prelude::Buffer::<#marker_ident>::new();
                #template_start
                let #buffer_ident = &mut #async_buffer_ident;
                #content_code
                #stream_script

                ::cheers::Raw::<_, #marker_ident>::dangerously_create(
                    #async_buffer_ident.rendered().into_inner()
                ).render()
            })
        }
    }

    fn stream_with_nested_tokens_expr(
        async_token: Token![async],
        scope_items: &[TokenStream],
        content_code: &TokenStream,
    ) -> TokenStream {
        let marker_ident = ElementNode::CONTEXT.marker_type();
        let buffer_ident = Generator::buffer_ident();
        let async_buffer_ident = async_buffer_ident();
        let key_ident = async_key_ident();
        let scope_ident = async_scope_ident();
        let template_start = stream_template_start();
        let stream_script = stream_script();

        quote! {
            ::cheers::__internal::futures::StreamExt::flat_map(
                ::cheers::__internal::futures::stream::once(#async_token move {
                    let #scope_ident = ::cheers::__internal::async_streams::AsyncScope::nested(
                        &#key_ident,
                    );
                    #(#scope_items)*
                    let mut #async_buffer_ident = ::cheers::prelude::Buffer::<#marker_ident>::new();
                    #template_start
                    let #buffer_ident = &mut #async_buffer_ident;
                    #content_code
                    #stream_script

                    let __cheers_parent_rendered = ::cheers::Raw::<_, #marker_ident>::dangerously_create(
                        #async_buffer_ident.rendered().into_inner()
                    ).render();

                    (__cheers_parent_rendered, #scope_ident.into_streams())
                }),
                |(__cheers_parent_rendered, __cheers_nested_streams)| {
                    ::cheers::__internal::futures::StreamExt::chain(
                        ::cheers::__internal::futures::stream::once(async move {
                            __cheers_parent_rendered
                        }),
                        ::cheers::__internal::futures::stream::select_all(
                            __cheers_nested_streams
                        ),
                    )
                },
            )
        }
    }

    fn add_data_ssr_key(&mut self) -> String {
        let key = {
            let span = self.async_token.span;
            let file = span.file();
            let start = span.start();
            let line = start.line;
            let column = start.column;

            let mut hasher = FxHasher::default();
            file.hash(&mut hasher);
            line.hash(&mut hasher);
            column.hash(&mut hasher);
            let hash64 = hasher.finish();
            let hash32 = (hash64 as u32) ^ ((hash64 >> 32) as u32);
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hash32.to_be_bytes())
        };
        let elem = self
            .else_block
            .nodes
            .0
            .get_mut(self.else_block_elem_idx)
            .expect("the parser to have found the else block's element");
        if let ElementNode::Element(elem) = elem {
            elem.attrs.push(Attribute::Regular {
                name: AttributeName::Unchecked(LitStr::new("data-ssr", Span::mixed_site())),
                kind: AttributeKind::Value {
                    value: AttributeValueNode::Ident(async_key_ident()),
                    toggle: None,
                },
            });
        } else {
            panic!("the else block's element node is not an element")
        }

        key
    }
}

impl Generate for Async {
    const CONTEXT: Context = ElementNode::CONTEXT;

    fn generate(&mut self, g: &mut Generator<'_>) {
        if !g.in_element_context() {
            g.push_diagnostic(
                syn::Error::new(
                    self.async_token.span,
                    "`@async` streams HTML, so it cannot appear in attribute values, JavaScript \
                     source (a `script` body or `js_script!`) or a `style` body.",
                )
                .to_compile_error(),
            );
            return;
        }

        g.mark_async();
        // Code in a shared closure cannot move its captures, so a block there is built ahead of
        // rendering unless it runs once per loop iteration or uses template bindings, which do not
        // exist ahead of rendering.
        let build_in_place = !g.in_shared_closure()
            || g.in_loop()
            || g.nodes_use_local_bindings(&self.async_block.nodes);

        let static_key = self.add_data_ssr_key();
        let has_nested_async = element_nodes_contain_async(&self.async_block.nodes.0);

        let async_token = self.async_token;
        let else_block = self.else_block.block(g);
        let key_ident = async_key_ident();
        let scope_ident = async_scope_ident();

        let async_block = g.with_in_loop(false, |g| {
            g.with_in_shared_closure(false, |g| {
                g.block_with(
                    self.async_block.brace_token,
                    |g| {
                        g.push(&mut self.async_block.nodes);
                    },
                    false,
                )
            })
        });
        let content_code = &async_block.stmts;
        debug_assert!(
            has_nested_async || async_block.async_scope_items.is_empty(),
            "only bodies with nested @async blocks define async scope items"
        );

        let async_stream = if has_nested_async {
            Self::stream_with_nested_tokens_expr(
                async_token,
                &async_block.async_scope_items,
                content_code,
            )
        } else {
            Self::stream_tokens_expr(async_token, content_code)
        };

        let static_key = static_async_key_expr(&static_key);
        let (instance, start_stream) = if build_in_place {
            let instances_ident = g.push_async_instances();
            (
                quote!(#instances_ident.next()),
                quote! {
                    #scope_ident.push(::std::boxed::Box::pin(#async_stream));
                },
            )
        } else {
            let slot_ident = g.push_async_slot(async_stream);
            (
                quote!(0),
                quote! {
                    #scope_ident.activate(&#slot_ident, #key_ident);
                },
            )
        };

        g.push_stmt(quote! {
            {
                let #key_ident = #scope_ident.key(#static_key, #instance);
                #else_block
                #start_stream
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use crate::{Document, generate::lazy};

    #[test]
    fn async_fallback_must_be_exactly_one_element() {
        for else_block in [
            quote!({
                Spinner;
            }),
            quote!({ "Loading" }),
            quote!({ p { "Loading" } p { "Still loading" } }),
            quote!({ "Loading" p {} }),
            quote!({ p {} @if slow { "Hang on" } }),
        ] {
            let Err(err) = lazy::<Document>(quote! {
                @async { p { (load().await) } } @else #else_block
            }) else {
                panic!("fallback {else_block} should be rejected");
            };
            assert!(
                err.to_string()
                    .contains("must render exactly one HTML element"),
                "{err}"
            );
        }

        for else_block in [
            quote!({ p { "Loading" } }),
            quote!({ @let label = "Loading"; div class="slot" { Spinner; (label) } }),
        ] {
            lazy::<Document>(quote! {
                @async { p { (load().await) } } @else #else_block
            })
            .unwrap_or_else(|err| panic!("fallback {else_block} should be accepted: {err}"));
        }
    }

    fn expand(tokens: proc_macro2::TokenStream) -> String {
        lazy::<Document>(tokens)
            .expect("document should generate")
            .to_string()
    }

    #[test]
    fn binding_free_async_uses_a_slot() {
        let expanded = expand(quote! {
            @if show {
                @async { p { (load().await) } } @else { p { "Loading" } }
            }
        });

        assert!(expanded.contains("AsyncSlot"), "{expanded}");
        assert!(!expanded.contains("AsyncInstances"), "{expanded}");
    }

    #[test]
    fn single_instance_async_markers_are_literals() {
        let expanded = expand(quote! {
            @async { p { (load().await) } } @else { p { "Loading" } }
        });

        assert!(!expanded.contains("format"), "{expanded}");
        assert!(
            expanded.contains("template_start : \"<template data-ssr="),
            "{expanded}"
        );
        assert!(expanded.contains("__ssrStream('"), "{expanded}");
    }

    #[test]
    fn async_in_loop_or_using_bindings_is_built_in_place() {
        for tokens in [
            quote! {
                @for _ in 0..3 {
                    @async { p { (load().await) } } @else { p { "Loading" } }
                }
            },
            quote! {
                @let id = 1;
                @async { p { (load(id).await) } } @else { p { "Loading" } }
            },
            quote! {
                @if let Some(name) = name {
                    @async { p { (format!("{name}")) } } @else { p { "Loading" } }
                }
            },
        ] {
            let expanded = expand(tokens);
            assert!(!expanded.contains("AsyncSlot"), "{expanded}");
            assert!(expanded.contains("AsyncInstances"), "{expanded}");
        }
    }

    #[test]
    fn names_that_are_not_binding_uses_do_not_force_in_place_async() {
        for tokens in [
            quote! {
                @let id = 1;
                @async { p { (user.id) } } @else { p { "Loading" } }
            },
            quote! {
                @let id = 1;
                @let p = 2;
                @async { p id="x" { "Loaded" } } @else { p { "Loading" } }
            },
            quote! {
                @let data = 1;
                @async {
                    @let data = load().await;
                    p { (data) }
                } @else { p { "Loading" } }
            },
        ] {
            let expanded = expand(tokens);
            assert!(expanded.contains("AsyncSlot"), "{expanded}");
        }
    }
}
