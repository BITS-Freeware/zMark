"""Tests for tools/check_abi.py: what the frozen C ABI allows."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import check_abi  # noqa: E402

BASE = """
#ifndef ZMARK_H
#define ZMARK_H
#define ZMARK_VERSION_MAJOR 1
#define ZMARK_FORMAT_HTML 0
enum zmark_status
#ifdef __cplusplus
  : int32_t
#endif // __cplusplus
 {
  /** ok */
  ZMARK_OK = 0,
  ZMARK_ERR_NULL = 1,
};
#ifndef __cplusplus
typedef int32_t zmark_status;
#endif // __cplusplus
typedef struct zmark_options zmark_options;
typedef void (*zmark_free_ctx)(void *ctx);
typedef struct zmark_span {
  const uint8_t *data;
  size_t len;
} zmark_span;
typedef struct zmark_table {
  size_t struct_size;
  void *ctx;
  zmark_free_ctx free_ctx;
} zmark_table;
#ifdef __cplusplus
extern "C" {
#endif // __cplusplus
const char *zmark_version(void);
zmark_status zmark_options_free(struct zmark_options *options);
#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus
#endif  /* ZMARK_H */
"""


def check(old: str, new: str):
    return check_abi.compare(check_abi.entries_of(old), check_abi.entries_of(new))


class CheckAbiTests(unittest.TestCase):
    def test_the_same_header_is_unchanged(self):
        self.assertEqual(check(BASE, BASE), ([], []))

    def test_comments_and_spacing_do_not_matter(self):
        respaced = BASE.replace("const char *zmark_version(void);",
                                "/* the version */\nconst   char*  zmark_version( void );")
        self.assertEqual(check(BASE, respaced), ([], []))

    def test_the_version_macros_are_not_frozen(self):
        bumped = BASE.replace("ZMARK_VERSION_MAJOR 1", "ZMARK_VERSION_MAJOR 1\n"
                              "#define ZMARK_VERSION_MINOR 4")
        self.assertEqual(check(BASE, bumped), ([], []))

    def test_c_plus_plus_only_lines_are_not_part_of_the_c_view(self):
        entries = check_abi.entries_of(BASE)
        self.assertEqual(entries["enum zmark_status"],
                         "enum zmark_status { ZMARK_OK = 0, ZMARK_ERR_NULL = 1 }")
        self.assertEqual(entries["typedef zmark_status"], "typedef int32_t zmark_status")

    def test_a_removed_function_breaks(self):
        broken, _ = check(BASE, BASE.replace("const char *zmark_version(void);\n", ""))
        self.assertEqual(len(broken), 1)
        self.assertIn("removed", broken[0])

    def test_a_changed_signature_breaks(self):
        broken, _ = check(BASE, BASE.replace("zmark_version(void)", "zmark_version(int x)"))
        self.assertIn("changed: function zmark_version", broken[0])

    def test_a_changed_constant_breaks(self):
        broken, _ = check(BASE, BASE.replace("ZMARK_FORMAT_HTML 0", "ZMARK_FORMAT_HTML 4"))
        self.assertIn("define ZMARK_FORMAT_HTML", broken[0])

    def test_a_plain_struct_cannot_grow(self):
        grown = BASE.replace("  size_t len;\n} zmark_span;", "  size_t len;\n  int x;\n} zmark_span;")
        broken, _ = check(BASE, grown)
        self.assertIn("struct zmark_span must not change", broken[0])

    def test_a_sized_struct_may_append_fields(self):
        grown = BASE.replace("  zmark_free_ctx free_ctx;\n} zmark_table;",
                             "  zmark_free_ctx free_ctx;\n  zmark_free_ctx later;\n} zmark_table;")
        broken, added = check(BASE, grown)
        self.assertEqual(broken, [])
        self.assertEqual(added, ["appended to struct zmark_table: zmark_free_ctx later"])

    def test_a_sized_struct_may_not_reorder_fields(self):
        reordered = BASE.replace("  void *ctx;\n  zmark_free_ctx free_ctx;",
                                 "  zmark_free_ctx free_ctx;\n  void *ctx;")
        broken, _ = check(BASE, reordered)
        self.assertIn("only appends", broken[0])

    def test_an_enum_may_gain_values_but_not_renumber(self):
        grown = BASE.replace("ZMARK_ERR_NULL = 1,", "ZMARK_ERR_NULL = 1,\n  ZMARK_ERR_NEW = 2,")
        self.assertEqual(check(BASE, grown), ([], ["added to enum zmark_status: ZMARK_ERR_NEW = 2"]))
        renumbered = BASE.replace("ZMARK_ERR_NULL = 1", "ZMARK_ERR_NULL = 3")
        broken, _ = check(BASE, renumbered)
        self.assertIn("ZMARK_ERR_NULL = 1", broken[0])

    def test_a_new_function_is_an_addition(self):
        grown = BASE.replace("const char *zmark_version(void);",
                             "const char *zmark_version(void);\nuint32_t zmark_new(void);")
        self.assertEqual(check(BASE, grown), ([], ["added: uint32_t zmark_new(void)"]))


if __name__ == "__main__":
    unittest.main()
