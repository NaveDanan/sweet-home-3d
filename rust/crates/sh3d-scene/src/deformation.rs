//! Named joint hierarchy built by Java's ModelManager for OBJ furniture.
use glam::{Mat4, Vec4};
use sh3d_core::Transformation;
use std::collections::BTreeMap;

const MANNEQUIN: &str = "sweethome3d_mannequin_";

/// Dependencies encoded by reference shapes such as
/// `sweethome3d_hinge_2_and_sweethome3d_opening_on_rail_1`.
/// The reference shape moves with its parent, while its opening also receives
/// the local hinge transformation.
pub struct ModelJointHierarchy {
    parents: BTreeMap<String, String>,
}

impl ModelJointHierarchy {
    pub fn new<'a>(groups: impl IntoIterator<Item = &'a str>) -> Self {
        let mut parents = BTreeMap::new();
        for group in groups {
            if let Some(joint) = reference_joint(group)
                && let Some((_, suffix)) = group.split_once("_and_")
                && let Some(parent) = model_joint_chain(suffix).last()
                && parent != &joint
            {
                parents.insert(joint, parent.clone());
            }
        }
        Self { parents }
    }

    pub fn chain(&self, group: &str) -> Vec<String> {
        let mut chain = model_joint_chain(group);
        // A joint's reference geometry belongs to its parent, not itself.
        if chain.is_empty()
            && let Some(reference) = reference_joint(group)
            && let Some(parent) = self.parents.get(&reference)
        {
            chain.push(parent.clone());
        }
        while let Some(parent) = chain.first().and_then(|joint| self.parents.get(joint)) {
            // Malformed cyclic model names must not hang loading or editing.
            if chain.contains(parent) {
                break;
            }
            chain.insert(0, parent.clone());
        }
        chain
    }
}

fn reference_joint(group: &str) -> Option<String> {
    for prefix in [
        "sweethome3d_hinge_",
        "sweethome3d_rail_",
        "sweethome3d_ball_",
    ] {
        if let Some(suffix) = group.strip_prefix(prefix) {
            let id: String = suffix.chars().take_while(char::is_ascii_digit).collect();
            if !id.is_empty() {
                return Some(format!("{prefix}{id}"));
            }
        }
    }
    None
}

/// Joint names from the outermost parent to the joint moving this shape.
pub fn model_joint_chain(group: &str) -> Vec<String> {
    if let Some(part) = group.strip_prefix(MANNEQUIN) {
        let mut chain = Vec::new();
        if ["chest", "neck", "head"]
            .iter()
            .any(|p| part.starts_with(p))
        {
            chain.push("abdomen_chest".to_owned());
            if part.starts_with("head") {
                chain.push("neck".to_owned());
            }
        } else if part.starts_with("pelvis") {
            chain.push("abdomen_pelvis".to_owned());
        } else {
            for side in ["left", "right"] {
                if let Some(limb) = part.strip_prefix(&format!("{side}_")) {
                    let arm = ["shoulder", "arm", "elbow", "forearm", "wrist", "hand"];
                    let leg = ["hip", "thigh", "knee", "leg", "ankle", "foot"];
                    if let Some((segments, root)) = if arm.iter().any(|p| limb.starts_with(p)) {
                        Some((arm, "abdomen_chest"))
                    } else if leg.iter().any(|p| limb.starts_with(p)) {
                        Some((leg, "abdomen_pelvis"))
                    } else {
                        None
                    } {
                        chain.push(root.to_owned());
                        let index = segments.iter().position(|p| limb.starts_with(p)).unwrap();
                        for joint_index in (0..index).step_by(2) {
                            chain.push(format!("{side}_{}", segments[joint_index]));
                        }
                    }
                }
            }
        }
        return chain
            .into_iter()
            .map(|name| format!("{MANNEQUIN}{name}"))
            .collect();
    }
    for (shape, joint) in [
        ("opening_on_hinge_", "hinge_"),
        ("window_pane_on_hinge_", "hinge_"),
        ("mirror_on_hinge_", "hinge_"),
        ("opening_on_rail_", "rail_"),
        ("window_pane_on_rail_", "rail_"),
        ("mirror_on_rail_", "rail_"),
        ("arm_on_ball_", "ball_"),
    ] {
        if let Some(suffix) = group.strip_prefix(&format!("sweethome3d_{shape}")) {
            let id: String = suffix.chars().take_while(char::is_ascii_digit).collect();
            if !id.is_empty() {
                return vec![format!("sweethome3d_{joint}{id}")];
            }
        }
    }
    Vec::new()
}

/// Compose in hierarchy order, independent of XML transformation order.
pub fn model_joint_transform(chain: &[String], transformations: &[Transformation]) -> Mat4 {
    chain.iter().fold(Mat4::IDENTITY, |combined, name| {
        let matrix = transformations
            .iter()
            .find(|t| &t.name == name)
            .map(|t| {
                let m = t.matrix;
                Mat4::from_cols(
                    Vec4::new(m[0], m[4], m[8], 0.0),
                    Vec4::new(m[1], m[5], m[9], 0.0),
                    Vec4::new(m[2], m[6], m[10], 0.0),
                    Vec4::new(m[3], m[7], m[11], 1.0),
                )
            })
            .unwrap_or(Mat4::IDENTITY);
        combined * matrix
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    #[test]
    fn hand_inherits_chest_shoulder_elbow_and_wrist_in_hierarchy_order() {
        let chain = model_joint_chain("sweethome3d_mannequin_left_hand_mesh");
        assert_eq!(
            chain,
            ["abdomen_chest", "left_shoulder", "left_elbow", "left_wrist"]
                .map(|p| format!("{MANNEQUIN}{p}"))
        );
        let make = |name: &str, m: Mat4| Transformation {
            name: format!("{MANNEQUIN}{name}"),
            matrix: m.transpose().to_cols_array()[..12].try_into().unwrap(),
        };
        let transforms = [
            make("left_wrist", Mat4::from_translation(Vec3::X)),
            make(
                "abdomen_chest",
                Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2),
            ),
        ];
        assert!(
            model_joint_transform(&chain, &transforms)
                .transform_point3(Vec3::ZERO)
                .distance(Vec3::Y)
                < 1e-5
        );
        assert_eq!(
            model_joint_chain("sweethome3d_mannequin_left_wrist").len(),
            3
        );
        assert_eq!(
            model_joint_chain("sweethome3d_mannequin_abdomen"),
            Vec::<String>::new()
        );
    }
    #[test]
    fn numbered_joints_do_not_confuse_one_and_ten() {
        assert_eq!(
            model_joint_chain("sweethome3d_opening_on_hinge_10_frame"),
            ["sweethome3d_hinge_10"]
        );
    }

    #[test]
    fn nested_hinge_on_rail_moves_reference_and_opening_in_correct_order() {
        let hierarchy = ModelJointHierarchy::new([
            "sweethome3d_hinge_2_and_sweethome3d_opening_on_rail_1",
            "sweethome3d_ball_1_and_sweethome3d_opening_on_hinge_2",
        ]);
        assert_eq!(
            hierarchy.chain("sweethome3d_opening_on_hinge_2"),
            ["sweethome3d_rail_1", "sweethome3d_hinge_2"]
        );
        assert_eq!(
            hierarchy.chain("sweethome3d_hinge_2_and_sweethome3d_opening_on_rail_1"),
            ["sweethome3d_rail_1"]
        );
        assert_eq!(
            hierarchy.chain("sweethome3d_arm_on_ball_1"),
            [
                "sweethome3d_rail_1",
                "sweethome3d_hinge_2",
                "sweethome3d_ball_1"
            ]
        );
        assert_eq!(
            hierarchy.chain("sweethome3d_ball_1"),
            ["sweethome3d_rail_1", "sweethome3d_hinge_2"]
        );
    }
}
