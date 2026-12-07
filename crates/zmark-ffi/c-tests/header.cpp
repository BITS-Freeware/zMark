// The header compiles as C++ and survives a second inclusion
// (decision 0069). Built and run by run.sh.
#include "zmark.h"
#include "zmark.h"

int main() {
    return zmark_version() == nullptr || zmark_version_major() != ZMARK_VERSION_MAJOR;
}
