//! Names of the objects recognized, shared by the built-in engines.

/// Labels of the 80 COCO classes, in model order.
pub(crate) const COCO: [&str; 80] = [
    "person",
    "bicycle",
    "car",
    "motorcycle",
    "airplane",
    "bus",
    "train",
    "truck",
    "boat",
    "traffic light",
    "fire hydrant",
    "stop sign",
    "parking meter",
    "bench",
    "bird",
    "cat",
    "dog",
    "horse",
    "sheep",
    "cow",
    "elephant",
    "bear",
    "zebra",
    "giraffe",
    "backpack",
    "umbrella",
    "handbag",
    "tie",
    "suitcase",
    "frisbee",
    "skis",
    "snowboard",
    "sports ball",
    "kite",
    "baseball bat",
    "baseball glove",
    "skateboard",
    "surfboard",
    "tennis racket",
    "bottle",
    "wine glass",
    "cup",
    "fork",
    "knife",
    "spoon",
    "bowl",
    "banana",
    "apple",
    "sandwich",
    "orange",
    "broccoli",
    "carrot",
    "hot dog",
    "pizza",
    "donut",
    "cake",
    "chair",
    "couch",
    "potted plant",
    "bed",
    "dining table",
    "toilet",
    "tv",
    "laptop",
    "mouse",
    "remote",
    "keyboard",
    "cell phone",
    "microwave",
    "oven",
    "toaster",
    "sink",
    "refrigerator",
    "book",
    "clock",
    "vase",
    "scissors",
    "teddy bear",
    "hair drier",
    "toothbrush",
];

/// Identifier of each of the 80 [`COCO`] classes in the 91-class numbering
/// of the original COCO annotations (with gaps: 11, 25, 28…), which the SSD
/// models of the Coral use (`coco_labels.txt` of google-coral/test_data).
#[cfg(feature = "edgetpu")]
pub(crate) const COCO91_IDS: [u8; 80] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 26, 27,
    30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54,
    55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 66, 69, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 83,
    84, 85, 86, 87, 88, 89,
];

/// Name of the COCO-91 class `id`; `None` for the ids no class uses.
#[cfg(feature = "edgetpu")]
pub(crate) fn coco91(id: usize) -> Option<&'static str> {
    COCO91_IDS
        .iter()
        .position(|&i| usize::from(i) == id)
        .map(|index| COCO[index])
}

#[cfg(all(test, feature = "edgetpu"))]
mod tests {
    use super::*;

    #[test]
    fn coco91_follows_the_coral_label_file() {
        // Lines of coco_labels.txt: "0  person", "7  truck", "12  stop sign",
        // "89  toothbrush"; 11 and 25 are not used.
        assert_eq!(coco91(0), Some("person"));
        assert_eq!(coco91(7), Some("truck"));
        assert_eq!(coco91(11), None);
        assert_eq!(coco91(12), Some("stop sign"));
        assert_eq!(coco91(25), None);
        assert_eq!(coco91(62), Some("couch"));
        assert_eq!(coco91(89), Some("toothbrush"));
        assert_eq!(coco91(90), None);
        assert!(COCO91_IDS.windows(2).all(|w| w[0] < w[1]));
    }
}
