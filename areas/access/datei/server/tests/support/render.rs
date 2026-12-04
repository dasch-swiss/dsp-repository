//! The renderer's entry points as methods on an open `IrDb`, as the incubator's tests called them:
//! `datei-web` takes a `ReadHandle`, and the engine's `impl IrDb` wrappers did not move.

use std::collections::{HashMap, HashSet};

use datei_store_build::ir::query::RenderNode;
use datei_store_build::ir::types::RenderEvent;
use datei_store_build::ir::view_spec::ValueVariant;
use datei_store_build::ir::{IrDb, IrError, NodeId, ViewId};
use datei_store_build::processing::dom_generator_ir::MarkMap;
use datei_store_build::processing::label_generator::RegexCache;
use datei_store_build::viewer::entity_links::EntityLinks;
use datei_store_build::viewer::render::UnitEvents;
use datei_web::viewer::carried_query::CarriedQuery;
use datei_web::viewer::{render_chunk, HighlightSpec, RequestParams};
use datei_web::ReadHandle;

pub trait RenderExt {
    fn render_html_for_chunk(&self, view: ViewId, chunk_idx: usize) -> Result<String, IrError>;
    fn render_html_for_chunk_with_variants(
        &self,
        view: ViewId,
        chunk_idx: usize,
        value_variants: &[ValueVariant],
        highlight: &HighlightSpec,
        params: &RequestParams,
    ) -> Result<String, IrError>;
    fn render_range(&self, root: NodeId, doc_order_end: i64) -> Result<Vec<RenderEvent>, IrError>;
    fn render_unit_range(
        &self,
        chain: &[RenderNode],
        range_start: NodeId,
        range_end: i64,
        value_variants: &[ValueVariant],
    ) -> Result<UnitEvents, IrError>;
    fn reopened_chain(&self, node: NodeId, top: Option<NodeId>) -> Result<Vec<RenderNode>, IrError>;
    #[allow(clippy::too_many_arguments)]
    fn render_html_for_chunk_with_links(
        &self,
        view: ViewId,
        chunk_idx: usize,
        value_variants: &[ValueVariant],
        highlight: &HighlightSpec,
        params: &RequestParams,
        marks: Option<&MarkMap>,
        links: &EntityLinks,
    ) -> Result<String, IrError>;
    fn carried_query(&self, view: ViewId, query: &HashMap<String, String>) -> Result<CarriedQuery, IrError>;
}

impl RenderExt for IrDb {
    fn render_html_for_chunk(&self, view: ViewId, chunk_idx: usize) -> Result<String, IrError> {
        render_chunk::render_html_for_chunk(&ReadHandle::new(self.conn()), view, chunk_idx)
    }

    fn render_html_for_chunk_with_variants(
        &self,
        view: ViewId,
        chunk_idx: usize,
        value_variants: &[ValueVariant],
        highlight: &HighlightSpec,
        params: &RequestParams,
    ) -> Result<String, IrError> {
        render_chunk::render_html_for_chunk_with_variants(
            &ReadHandle::new(self.conn()),
            view,
            chunk_idx,
            value_variants,
            highlight,
            params,
        )
    }

    fn render_range(&self, root: NodeId, doc_order_end: i64) -> Result<Vec<RenderEvent>, IrError> {
        datei_store_build::viewer::render::render_range(self.conn(), root, doc_order_end)
    }

    fn render_unit_range(
        &self,
        chain: &[RenderNode],
        range_start: NodeId,
        range_end: i64,
        value_variants: &[ValueVariant],
    ) -> Result<UnitEvents, IrError> {
        datei_store_build::viewer::render::render_unit_range(
            self.conn(),
            chain,
            range_start,
            range_end,
            value_variants,
            &mut RegexCache::new(),
            None::<&HashSet<NodeId>>,
        )
    }

    fn reopened_chain(&self, node: NodeId, top: Option<NodeId>) -> Result<Vec<RenderNode>, IrError> {
        datei_store_build::viewer::render_chunk::reopened_chain(self.conn(), node, top)
    }

    fn render_html_for_chunk_with_links(
        &self,
        view: ViewId,
        chunk_idx: usize,
        value_variants: &[ValueVariant],
        highlight: &HighlightSpec,
        params: &RequestParams,
        marks: Option<&MarkMap>,
        links: &EntityLinks,
    ) -> Result<String, IrError> {
        render_chunk::render_html_for_chunk_with_links(
            &ReadHandle::new(self.conn()),
            view,
            chunk_idx,
            value_variants,
            highlight,
            params,
            marks,
            links,
        )
    }

    fn carried_query(&self, view: ViewId, query: &HashMap<String, String>) -> Result<CarriedQuery, IrError> {
        CarriedQuery::for_view(&ReadHandle::new(self.conn()), view, query)
    }
}
