//! `Scene` entry points for the diagnostic views (section cuts, cutaways, labelled faces).
//!
//! Part selection follows the studio preview: one named part, else the last modified part, or
//! every placed node with `whole_scene` (instances included; instances are drawn but not
//! labelled, since selectors apply to a part's own mesh).

use crate::label_view::{render_labels, LabelOptions, LabelPart, LabelSheet};
use crate::mesh::PolyMesh;
use crate::scene::{Scene, SceneError};
use crate::section_view::{
    cut_parts, render_cutaway_png, render_section_png, PlaneSpec, SectionCut,
};
use std::borrow::Cow;

/// A part as seen by a diagnostic view: name, world-space mesh, and whether it is a named part
/// (`true`) or an instance (`false`).
pub type ViewPart<'a> = (String, Cow<'a, PolyMesh>, bool);

impl Scene {
    /// Collect the parts a diagnostic view should show.
    pub fn view_parts(
        &self,
        part: Option<&str>,
        whole_scene: bool,
    ) -> Result<Vec<ViewPart<'_>>, SceneError> {
        if whole_scene {
            let names = self.part_names();
            let out: Vec<ViewPart<'_>> = self
                .placed_nodes()
                .map(|n| {
                    (
                        n.name.to_string(),
                        n.world_mesh(),
                        names.iter().any(|p| p == n.name) && n.trs.is_identity(),
                    )
                })
                .collect();
            if out.is_empty() {
                return Err(SceneError::EmptyScene);
            }
            return Ok(out);
        }
        let name = match part {
            Some(p) if !p.is_empty() => p.to_string(),
            _ => self
                .last_part_name()
                .ok_or(SceneError::EmptyScene)?
                .to_string(),
        };
        let mesh = self.get_part(&name)?;
        Ok(vec![(name, Cow::Borrowed(mesh.as_ref()), true)])
    }

    /// Cut the selected parts with a plane (`z=0.25`, `x`, `1,1,0@0.3`).
    pub fn section_cut(
        &self,
        plane: &str,
        part: Option<&str>,
        whole_scene: bool,
    ) -> Result<SectionCut, SceneError> {
        let spec = PlaneSpec::parse(plane).map_err(SceneError::OpFailed)?;
        let parts = self.view_parts(part, whole_scene)?;
        let refs: Vec<(String, &PolyMesh)> = parts
            .iter()
            .map(|(n, m, _)| (n.clone(), m.as_ref()))
            .collect();
        Ok(cut_parts(&refs, &spec, self.unit))
    }

    /// Section-cut PNG bytes plus the cut report.
    pub fn render_section_png_bytes(
        &self,
        plane: &str,
        part: Option<&str>,
        whole_scene: bool,
        size: usize,
    ) -> Result<(Vec<u8>, SectionCut), SceneError> {
        let cut = self.section_cut(plane, part, whole_scene)?;
        let png = render_section_png(&cut, size).map_err(SceneError::OpFailed)?;
        Ok((png, cut))
    }

    /// Cutaway studio view: parts clipped at the plane with capped (part-coloured) cut faces.
    pub fn render_cutaway_png_bytes(
        &self,
        plane: &str,
        part: Option<&str>,
        whole_scene: bool,
        size: usize,
        view: &str,
    ) -> Result<Vec<u8>, SceneError> {
        let spec = PlaneSpec::parse(plane).map_err(SceneError::OpFailed)?;
        let parts = self.view_parts(part, whole_scene)?;
        let refs: Vec<(String, &PolyMesh)> = parts
            .iter()
            .map(|(n, m, _)| (n.clone(), m.as_ref()))
            .collect();
        render_cutaway_png(&refs, &spec, size, view).map_err(SceneError::OpFailed)
    }

    /// Labelled view (PNG in `LabelSheet::png`) with the selector legend.
    pub fn render_labels(
        &self,
        part: Option<&str>,
        whole_scene: bool,
        opts: &LabelOptions,
    ) -> Result<LabelSheet, SceneError> {
        let parts = self.view_parts(part, whole_scene)?;
        let lp: Vec<LabelPart<'_>> = parts
            .iter()
            .map(|(n, m, named)| LabelPart {
                name: n.clone(),
                mesh: m.as_ref(),
                labelled: *named,
            })
            .collect();
        render_labels(&lp, opts).map_err(SceneError::OpFailed)
    }
}
