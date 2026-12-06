//! The HTML5 named character references, generated from the vendored
//! WHATWG `entities.json` (see `tools/README.md`). Regenerate with
//! `python3 tools/gen_entities.py`; do not edit by hand.
//!
//! The names and their replacement texts are each packed into one
//! string, with the end offset of every entry in a parallel table:
//! a quarter of the size of a table of string slices, which matters
//! in the WebAssembly module (decision 0068).

/// The number of entities.
pub(crate) const ENTITY_COUNT: usize = 2125;

/// The entity names, without the leading ampersand and trailing
/// semicolon, sorted (bytewise) for binary search and concatenated.
pub(crate) static ENTITY_NAMES: &str = concat!(
    "AElig",
    "AMP",
    "Aacute",
    "Abreve",
    "Acirc",
    "Acy",
    "Afr",
    "Agrave",
    "Alpha",
    "Amacr",
    "And",
    "Aogon",
    "Aopf",
    "ApplyFunction",
    "Aring",
    "Ascr",
    "Assign",
    "Atilde",
    "Auml",
    "Backslash",
    "Barv",
    "Barwed",
    "Bcy",
    "Because",
    "Bernoullis",
    "Beta",
    "Bfr",
    "Bopf",
    "Breve",
    "Bscr",
    "Bumpeq",
    "CHcy",
    "COPY",
    "Cacute",
    "Cap",
    "CapitalDifferentialD",
    "Cayleys",
    "Ccaron",
    "Ccedil",
    "Ccirc",
    "Cconint",
    "Cdot",
    "Cedilla",
    "CenterDot",
    "Cfr",
    "Chi",
    "CircleDot",
    "CircleMinus",
    "CirclePlus",
    "CircleTimes",
    "ClockwiseContourIntegral",
    "CloseCurlyDoubleQuote",
    "CloseCurlyQuote",
    "Colon",
    "Colone",
    "Congruent",
    "Conint",
    "ContourIntegral",
    "Copf",
    "Coproduct",
    "CounterClockwiseContourIntegral",
    "Cross",
    "Cscr",
    "Cup",
    "CupCap",
    "DD",
    "DDotrahd",
    "DJcy",
    "DScy",
    "DZcy",
    "Dagger",
    "Darr",
    "Dashv",
    "Dcaron",
    "Dcy",
    "Del",
    "Delta",
    "Dfr",
    "DiacriticalAcute",
    "DiacriticalDot",
    "DiacriticalDoubleAcute",
    "DiacriticalGrave",
    "DiacriticalTilde",
    "Diamond",
    "DifferentialD",
    "Dopf",
    "Dot",
    "DotDot",
    "DotEqual",
    "DoubleContourIntegral",
    "DoubleDot",
    "DoubleDownArrow",
    "DoubleLeftArrow",
    "DoubleLeftRightArrow",
    "DoubleLeftTee",
    "DoubleLongLeftArrow",
    "DoubleLongLeftRightArrow",
    "DoubleLongRightArrow",
    "DoubleRightArrow",
    "DoubleRightTee",
    "DoubleUpArrow",
    "DoubleUpDownArrow",
    "DoubleVerticalBar",
    "DownArrow",
    "DownArrowBar",
    "DownArrowUpArrow",
    "DownBreve",
    "DownLeftRightVector",
    "DownLeftTeeVector",
    "DownLeftVector",
    "DownLeftVectorBar",
    "DownRightTeeVector",
    "DownRightVector",
    "DownRightVectorBar",
    "DownTee",
    "DownTeeArrow",
    "Downarrow",
    "Dscr",
    "Dstrok",
    "ENG",
    "ETH",
    "Eacute",
    "Ecaron",
    "Ecirc",
    "Ecy",
    "Edot",
    "Efr",
    "Egrave",
    "Element",
    "Emacr",
    "EmptySmallSquare",
    "EmptyVerySmallSquare",
    "Eogon",
    "Eopf",
    "Epsilon",
    "Equal",
    "EqualTilde",
    "Equilibrium",
    "Escr",
    "Esim",
    "Eta",
    "Euml",
    "Exists",
    "ExponentialE",
    "Fcy",
    "Ffr",
    "FilledSmallSquare",
    "FilledVerySmallSquare",
    "Fopf",
    "ForAll",
    "Fouriertrf",
    "Fscr",
    "GJcy",
    "GT",
    "Gamma",
    "Gammad",
    "Gbreve",
    "Gcedil",
    "Gcirc",
    "Gcy",
    "Gdot",
    "Gfr",
    "Gg",
    "Gopf",
    "GreaterEqual",
    "GreaterEqualLess",
    "GreaterFullEqual",
    "GreaterGreater",
    "GreaterLess",
    "GreaterSlantEqual",
    "GreaterTilde",
    "Gscr",
    "Gt",
    "HARDcy",
    "Hacek",
    "Hat",
    "Hcirc",
    "Hfr",
    "HilbertSpace",
    "Hopf",
    "HorizontalLine",
    "Hscr",
    "Hstrok",
    "HumpDownHump",
    "HumpEqual",
    "IEcy",
    "IJlig",
    "IOcy",
    "Iacute",
    "Icirc",
    "Icy",
    "Idot",
    "Ifr",
    "Igrave",
    "Im",
    "Imacr",
    "ImaginaryI",
    "Implies",
    "Int",
    "Integral",
    "Intersection",
    "InvisibleComma",
    "InvisibleTimes",
    "Iogon",
    "Iopf",
    "Iota",
    "Iscr",
    "Itilde",
    "Iukcy",
    "Iuml",
    "Jcirc",
    "Jcy",
    "Jfr",
    "Jopf",
    "Jscr",
    "Jsercy",
    "Jukcy",
    "KHcy",
    "KJcy",
    "Kappa",
    "Kcedil",
    "Kcy",
    "Kfr",
    "Kopf",
    "Kscr",
    "LJcy",
    "LT",
    "Lacute",
    "Lambda",
    "Lang",
    "Laplacetrf",
    "Larr",
    "Lcaron",
    "Lcedil",
    "Lcy",
    "LeftAngleBracket",
    "LeftArrow",
    "LeftArrowBar",
    "LeftArrowRightArrow",
    "LeftCeiling",
    "LeftDoubleBracket",
    "LeftDownTeeVector",
    "LeftDownVector",
    "LeftDownVectorBar",
    "LeftFloor",
    "LeftRightArrow",
    "LeftRightVector",
    "LeftTee",
    "LeftTeeArrow",
    "LeftTeeVector",
    "LeftTriangle",
    "LeftTriangleBar",
    "LeftTriangleEqual",
    "LeftUpDownVector",
    "LeftUpTeeVector",
    "LeftUpVector",
    "LeftUpVectorBar",
    "LeftVector",
    "LeftVectorBar",
    "Leftarrow",
    "Leftrightarrow",
    "LessEqualGreater",
    "LessFullEqual",
    "LessGreater",
    "LessLess",
    "LessSlantEqual",
    "LessTilde",
    "Lfr",
    "Ll",
    "Lleftarrow",
    "Lmidot",
    "LongLeftArrow",
    "LongLeftRightArrow",
    "LongRightArrow",
    "Longleftarrow",
    "Longleftrightarrow",
    "Longrightarrow",
    "Lopf",
    "LowerLeftArrow",
    "LowerRightArrow",
    "Lscr",
    "Lsh",
    "Lstrok",
    "Lt",
    "Map",
    "Mcy",
    "MediumSpace",
    "Mellintrf",
    "Mfr",
    "MinusPlus",
    "Mopf",
    "Mscr",
    "Mu",
    "NJcy",
    "Nacute",
    "Ncaron",
    "Ncedil",
    "Ncy",
    "NegativeMediumSpace",
    "NegativeThickSpace",
    "NegativeThinSpace",
    "NegativeVeryThinSpace",
    "NestedGreaterGreater",
    "NestedLessLess",
    "NewLine",
    "Nfr",
    "NoBreak",
    "NonBreakingSpace",
    "Nopf",
    "Not",
    "NotCongruent",
    "NotCupCap",
    "NotDoubleVerticalBar",
    "NotElement",
    "NotEqual",
    "NotEqualTilde",
    "NotExists",
    "NotGreater",
    "NotGreaterEqual",
    "NotGreaterFullEqual",
    "NotGreaterGreater",
    "NotGreaterLess",
    "NotGreaterSlantEqual",
    "NotGreaterTilde",
    "NotHumpDownHump",
    "NotHumpEqual",
    "NotLeftTriangle",
    "NotLeftTriangleBar",
    "NotLeftTriangleEqual",
    "NotLess",
    "NotLessEqual",
    "NotLessGreater",
    "NotLessLess",
    "NotLessSlantEqual",
    "NotLessTilde",
    "NotNestedGreaterGreater",
    "NotNestedLessLess",
    "NotPrecedes",
    "NotPrecedesEqual",
    "NotPrecedesSlantEqual",
    "NotReverseElement",
    "NotRightTriangle",
    "NotRightTriangleBar",
    "NotRightTriangleEqual",
    "NotSquareSubset",
    "NotSquareSubsetEqual",
    "NotSquareSuperset",
    "NotSquareSupersetEqual",
    "NotSubset",
    "NotSubsetEqual",
    "NotSucceeds",
    "NotSucceedsEqual",
    "NotSucceedsSlantEqual",
    "NotSucceedsTilde",
    "NotSuperset",
    "NotSupersetEqual",
    "NotTilde",
    "NotTildeEqual",
    "NotTildeFullEqual",
    "NotTildeTilde",
    "NotVerticalBar",
    "Nscr",
    "Ntilde",
    "Nu",
    "OElig",
    "Oacute",
    "Ocirc",
    "Ocy",
    "Odblac",
    "Ofr",
    "Ograve",
    "Omacr",
    "Omega",
    "Omicron",
    "Oopf",
    "OpenCurlyDoubleQuote",
    "OpenCurlyQuote",
    "Or",
    "Oscr",
    "Oslash",
    "Otilde",
    "Otimes",
    "Ouml",
    "OverBar",
    "OverBrace",
    "OverBracket",
    "OverParenthesis",
    "PartialD",
    "Pcy",
    "Pfr",
    "Phi",
    "Pi",
    "PlusMinus",
    "Poincareplane",
    "Popf",
    "Pr",
    "Precedes",
    "PrecedesEqual",
    "PrecedesSlantEqual",
    "PrecedesTilde",
    "Prime",
    "Product",
    "Proportion",
    "Proportional",
    "Pscr",
    "Psi",
    "QUOT",
    "Qfr",
    "Qopf",
    "Qscr",
    "RBarr",
    "REG",
    "Racute",
    "Rang",
    "Rarr",
    "Rarrtl",
    "Rcaron",
    "Rcedil",
    "Rcy",
    "Re",
    "ReverseElement",
    "ReverseEquilibrium",
    "ReverseUpEquilibrium",
    "Rfr",
    "Rho",
    "RightAngleBracket",
    "RightArrow",
    "RightArrowBar",
    "RightArrowLeftArrow",
    "RightCeiling",
    "RightDoubleBracket",
    "RightDownTeeVector",
    "RightDownVector",
    "RightDownVectorBar",
    "RightFloor",
    "RightTee",
    "RightTeeArrow",
    "RightTeeVector",
    "RightTriangle",
    "RightTriangleBar",
    "RightTriangleEqual",
    "RightUpDownVector",
    "RightUpTeeVector",
    "RightUpVector",
    "RightUpVectorBar",
    "RightVector",
    "RightVectorBar",
    "Rightarrow",
    "Ropf",
    "RoundImplies",
    "Rrightarrow",
    "Rscr",
    "Rsh",
    "RuleDelayed",
    "SHCHcy",
    "SHcy",
    "SOFTcy",
    "Sacute",
    "Sc",
    "Scaron",
    "Scedil",
    "Scirc",
    "Scy",
    "Sfr",
    "ShortDownArrow",
    "ShortLeftArrow",
    "ShortRightArrow",
    "ShortUpArrow",
    "Sigma",
    "SmallCircle",
    "Sopf",
    "Sqrt",
    "Square",
    "SquareIntersection",
    "SquareSubset",
    "SquareSubsetEqual",
    "SquareSuperset",
    "SquareSupersetEqual",
    "SquareUnion",
    "Sscr",
    "Star",
    "Sub",
    "Subset",
    "SubsetEqual",
    "Succeeds",
    "SucceedsEqual",
    "SucceedsSlantEqual",
    "SucceedsTilde",
    "SuchThat",
    "Sum",
    "Sup",
    "Superset",
    "SupersetEqual",
    "Supset",
    "THORN",
    "TRADE",
    "TSHcy",
    "TScy",
    "Tab",
    "Tau",
    "Tcaron",
    "Tcedil",
    "Tcy",
    "Tfr",
    "Therefore",
    "Theta",
    "ThickSpace",
    "ThinSpace",
    "Tilde",
    "TildeEqual",
    "TildeFullEqual",
    "TildeTilde",
    "Topf",
    "TripleDot",
    "Tscr",
    "Tstrok",
    "Uacute",
    "Uarr",
    "Uarrocir",
    "Ubrcy",
    "Ubreve",
    "Ucirc",
    "Ucy",
    "Udblac",
    "Ufr",
    "Ugrave",
    "Umacr",
    "UnderBar",
    "UnderBrace",
    "UnderBracket",
    "UnderParenthesis",
    "Union",
    "UnionPlus",
    "Uogon",
    "Uopf",
    "UpArrow",
    "UpArrowBar",
    "UpArrowDownArrow",
    "UpDownArrow",
    "UpEquilibrium",
    "UpTee",
    "UpTeeArrow",
    "Uparrow",
    "Updownarrow",
    "UpperLeftArrow",
    "UpperRightArrow",
    "Upsi",
    "Upsilon",
    "Uring",
    "Uscr",
    "Utilde",
    "Uuml",
    "VDash",
    "Vbar",
    "Vcy",
    "Vdash",
    "Vdashl",
    "Vee",
    "Verbar",
    "Vert",
    "VerticalBar",
    "VerticalLine",
    "VerticalSeparator",
    "VerticalTilde",
    "VeryThinSpace",
    "Vfr",
    "Vopf",
    "Vscr",
    "Vvdash",
    "Wcirc",
    "Wedge",
    "Wfr",
    "Wopf",
    "Wscr",
    "Xfr",
    "Xi",
    "Xopf",
    "Xscr",
    "YAcy",
    "YIcy",
    "YUcy",
    "Yacute",
    "Ycirc",
    "Ycy",
    "Yfr",
    "Yopf",
    "Yscr",
    "Yuml",
    "ZHcy",
    "Zacute",
    "Zcaron",
    "Zcy",
    "Zdot",
    "ZeroWidthSpace",
    "Zeta",
    "Zfr",
    "Zopf",
    "Zscr",
    "aacute",
    "abreve",
    "ac",
    "acE",
    "acd",
    "acirc",
    "acute",
    "acy",
    "aelig",
    "af",
    "afr",
    "agrave",
    "alefsym",
    "aleph",
    "alpha",
    "amacr",
    "amalg",
    "amp",
    "and",
    "andand",
    "andd",
    "andslope",
    "andv",
    "ang",
    "ange",
    "angle",
    "angmsd",
    "angmsdaa",
    "angmsdab",
    "angmsdac",
    "angmsdad",
    "angmsdae",
    "angmsdaf",
    "angmsdag",
    "angmsdah",
    "angrt",
    "angrtvb",
    "angrtvbd",
    "angsph",
    "angst",
    "angzarr",
    "aogon",
    "aopf",
    "ap",
    "apE",
    "apacir",
    "ape",
    "apid",
    "apos",
    "approx",
    "approxeq",
    "aring",
    "ascr",
    "ast",
    "asymp",
    "asympeq",
    "atilde",
    "auml",
    "awconint",
    "awint",
    "bNot",
    "backcong",
    "backepsilon",
    "backprime",
    "backsim",
    "backsimeq",
    "barvee",
    "barwed",
    "barwedge",
    "bbrk",
    "bbrktbrk",
    "bcong",
    "bcy",
    "bdquo",
    "becaus",
    "because",
    "bemptyv",
    "bepsi",
    "bernou",
    "beta",
    "beth",
    "between",
    "bfr",
    "bigcap",
    "bigcirc",
    "bigcup",
    "bigodot",
    "bigoplus",
    "bigotimes",
    "bigsqcup",
    "bigstar",
    "bigtriangledown",
    "bigtriangleup",
    "biguplus",
    "bigvee",
    "bigwedge",
    "bkarow",
    "blacklozenge",
    "blacksquare",
    "blacktriangle",
    "blacktriangledown",
    "blacktriangleleft",
    "blacktriangleright",
    "blank",
    "blk12",
    "blk14",
    "blk34",
    "block",
    "bne",
    "bnequiv",
    "bnot",
    "bopf",
    "bot",
    "bottom",
    "bowtie",
    "boxDL",
    "boxDR",
    "boxDl",
    "boxDr",
    "boxH",
    "boxHD",
    "boxHU",
    "boxHd",
    "boxHu",
    "boxUL",
    "boxUR",
    "boxUl",
    "boxUr",
    "boxV",
    "boxVH",
    "boxVL",
    "boxVR",
    "boxVh",
    "boxVl",
    "boxVr",
    "boxbox",
    "boxdL",
    "boxdR",
    "boxdl",
    "boxdr",
    "boxh",
    "boxhD",
    "boxhU",
    "boxhd",
    "boxhu",
    "boxminus",
    "boxplus",
    "boxtimes",
    "boxuL",
    "boxuR",
    "boxul",
    "boxur",
    "boxv",
    "boxvH",
    "boxvL",
    "boxvR",
    "boxvh",
    "boxvl",
    "boxvr",
    "bprime",
    "breve",
    "brvbar",
    "bscr",
    "bsemi",
    "bsim",
    "bsime",
    "bsol",
    "bsolb",
    "bsolhsub",
    "bull",
    "bullet",
    "bump",
    "bumpE",
    "bumpe",
    "bumpeq",
    "cacute",
    "cap",
    "capand",
    "capbrcup",
    "capcap",
    "capcup",
    "capdot",
    "caps",
    "caret",
    "caron",
    "ccaps",
    "ccaron",
    "ccedil",
    "ccirc",
    "ccups",
    "ccupssm",
    "cdot",
    "cedil",
    "cemptyv",
    "cent",
    "centerdot",
    "cfr",
    "chcy",
    "check",
    "checkmark",
    "chi",
    "cir",
    "cirE",
    "circ",
    "circeq",
    "circlearrowleft",
    "circlearrowright",
    "circledR",
    "circledS",
    "circledast",
    "circledcirc",
    "circleddash",
    "cire",
    "cirfnint",
    "cirmid",
    "cirscir",
    "clubs",
    "clubsuit",
    "colon",
    "colone",
    "coloneq",
    "comma",
    "commat",
    "comp",
    "compfn",
    "complement",
    "complexes",
    "cong",
    "congdot",
    "conint",
    "copf",
    "coprod",
    "copy",
    "copysr",
    "crarr",
    "cross",
    "cscr",
    "csub",
    "csube",
    "csup",
    "csupe",
    "ctdot",
    "cudarrl",
    "cudarrr",
    "cuepr",
    "cuesc",
    "cularr",
    "cularrp",
    "cup",
    "cupbrcap",
    "cupcap",
    "cupcup",
    "cupdot",
    "cupor",
    "cups",
    "curarr",
    "curarrm",
    "curlyeqprec",
    "curlyeqsucc",
    "curlyvee",
    "curlywedge",
    "curren",
    "curvearrowleft",
    "curvearrowright",
    "cuvee",
    "cuwed",
    "cwconint",
    "cwint",
    "cylcty",
    "dArr",
    "dHar",
    "dagger",
    "daleth",
    "darr",
    "dash",
    "dashv",
    "dbkarow",
    "dblac",
    "dcaron",
    "dcy",
    "dd",
    "ddagger",
    "ddarr",
    "ddotseq",
    "deg",
    "delta",
    "demptyv",
    "dfisht",
    "dfr",
    "dharl",
    "dharr",
    "diam",
    "diamond",
    "diamondsuit",
    "diams",
    "die",
    "digamma",
    "disin",
    "div",
    "divide",
    "divideontimes",
    "divonx",
    "djcy",
    "dlcorn",
    "dlcrop",
    "dollar",
    "dopf",
    "dot",
    "doteq",
    "doteqdot",
    "dotminus",
    "dotplus",
    "dotsquare",
    "doublebarwedge",
    "downarrow",
    "downdownarrows",
    "downharpoonleft",
    "downharpoonright",
    "drbkarow",
    "drcorn",
    "drcrop",
    "dscr",
    "dscy",
    "dsol",
    "dstrok",
    "dtdot",
    "dtri",
    "dtrif",
    "duarr",
    "duhar",
    "dwangle",
    "dzcy",
    "dzigrarr",
    "eDDot",
    "eDot",
    "eacute",
    "easter",
    "ecaron",
    "ecir",
    "ecirc",
    "ecolon",
    "ecy",
    "edot",
    "ee",
    "efDot",
    "efr",
    "eg",
    "egrave",
    "egs",
    "egsdot",
    "el",
    "elinters",
    "ell",
    "els",
    "elsdot",
    "emacr",
    "empty",
    "emptyset",
    "emptyv",
    "emsp",
    "emsp13",
    "emsp14",
    "eng",
    "ensp",
    "eogon",
    "eopf",
    "epar",
    "eparsl",
    "eplus",
    "epsi",
    "epsilon",
    "epsiv",
    "eqcirc",
    "eqcolon",
    "eqsim",
    "eqslantgtr",
    "eqslantless",
    "equals",
    "equest",
    "equiv",
    "equivDD",
    "eqvparsl",
    "erDot",
    "erarr",
    "escr",
    "esdot",
    "esim",
    "eta",
    "eth",
    "euml",
    "euro",
    "excl",
    "exist",
    "expectation",
    "exponentiale",
    "fallingdotseq",
    "fcy",
    "female",
    "ffilig",
    "fflig",
    "ffllig",
    "ffr",
    "filig",
    "fjlig",
    "flat",
    "fllig",
    "fltns",
    "fnof",
    "fopf",
    "forall",
    "fork",
    "forkv",
    "fpartint",
    "frac12",
    "frac13",
    "frac14",
    "frac15",
    "frac16",
    "frac18",
    "frac23",
    "frac25",
    "frac34",
    "frac35",
    "frac38",
    "frac45",
    "frac56",
    "frac58",
    "frac78",
    "frasl",
    "frown",
    "fscr",
    "gE",
    "gEl",
    "gacute",
    "gamma",
    "gammad",
    "gap",
    "gbreve",
    "gcirc",
    "gcy",
    "gdot",
    "ge",
    "gel",
    "geq",
    "geqq",
    "geqslant",
    "ges",
    "gescc",
    "gesdot",
    "gesdoto",
    "gesdotol",
    "gesl",
    "gesles",
    "gfr",
    "gg",
    "ggg",
    "gimel",
    "gjcy",
    "gl",
    "glE",
    "gla",
    "glj",
    "gnE",
    "gnap",
    "gnapprox",
    "gne",
    "gneq",
    "gneqq",
    "gnsim",
    "gopf",
    "grave",
    "gscr",
    "gsim",
    "gsime",
    "gsiml",
    "gt",
    "gtcc",
    "gtcir",
    "gtdot",
    "gtlPar",
    "gtquest",
    "gtrapprox",
    "gtrarr",
    "gtrdot",
    "gtreqless",
    "gtreqqless",
    "gtrless",
    "gtrsim",
    "gvertneqq",
    "gvnE",
    "hArr",
    "hairsp",
    "half",
    "hamilt",
    "hardcy",
    "harr",
    "harrcir",
    "harrw",
    "hbar",
    "hcirc",
    "hearts",
    "heartsuit",
    "hellip",
    "hercon",
    "hfr",
    "hksearow",
    "hkswarow",
    "hoarr",
    "homtht",
    "hookleftarrow",
    "hookrightarrow",
    "hopf",
    "horbar",
    "hscr",
    "hslash",
    "hstrok",
    "hybull",
    "hyphen",
    "iacute",
    "ic",
    "icirc",
    "icy",
    "iecy",
    "iexcl",
    "iff",
    "ifr",
    "igrave",
    "ii",
    "iiiint",
    "iiint",
    "iinfin",
    "iiota",
    "ijlig",
    "imacr",
    "image",
    "imagline",
    "imagpart",
    "imath",
    "imof",
    "imped",
    "in",
    "incare",
    "infin",
    "infintie",
    "inodot",
    "int",
    "intcal",
    "integers",
    "intercal",
    "intlarhk",
    "intprod",
    "iocy",
    "iogon",
    "iopf",
    "iota",
    "iprod",
    "iquest",
    "iscr",
    "isin",
    "isinE",
    "isindot",
    "isins",
    "isinsv",
    "isinv",
    "it",
    "itilde",
    "iukcy",
    "iuml",
    "jcirc",
    "jcy",
    "jfr",
    "jmath",
    "jopf",
    "jscr",
    "jsercy",
    "jukcy",
    "kappa",
    "kappav",
    "kcedil",
    "kcy",
    "kfr",
    "kgreen",
    "khcy",
    "kjcy",
    "kopf",
    "kscr",
    "lAarr",
    "lArr",
    "lAtail",
    "lBarr",
    "lE",
    "lEg",
    "lHar",
    "lacute",
    "laemptyv",
    "lagran",
    "lambda",
    "lang",
    "langd",
    "langle",
    "lap",
    "laquo",
    "larr",
    "larrb",
    "larrbfs",
    "larrfs",
    "larrhk",
    "larrlp",
    "larrpl",
    "larrsim",
    "larrtl",
    "lat",
    "latail",
    "late",
    "lates",
    "lbarr",
    "lbbrk",
    "lbrace",
    "lbrack",
    "lbrke",
    "lbrksld",
    "lbrkslu",
    "lcaron",
    "lcedil",
    "lceil",
    "lcub",
    "lcy",
    "ldca",
    "ldquo",
    "ldquor",
    "ldrdhar",
    "ldrushar",
    "ldsh",
    "le",
    "leftarrow",
    "leftarrowtail",
    "leftharpoondown",
    "leftharpoonup",
    "leftleftarrows",
    "leftrightarrow",
    "leftrightarrows",
    "leftrightharpoons",
    "leftrightsquigarrow",
    "leftthreetimes",
    "leg",
    "leq",
    "leqq",
    "leqslant",
    "les",
    "lescc",
    "lesdot",
    "lesdoto",
    "lesdotor",
    "lesg",
    "lesges",
    "lessapprox",
    "lessdot",
    "lesseqgtr",
    "lesseqqgtr",
    "lessgtr",
    "lesssim",
    "lfisht",
    "lfloor",
    "lfr",
    "lg",
    "lgE",
    "lhard",
    "lharu",
    "lharul",
    "lhblk",
    "ljcy",
    "ll",
    "llarr",
    "llcorner",
    "llhard",
    "lltri",
    "lmidot",
    "lmoust",
    "lmoustache",
    "lnE",
    "lnap",
    "lnapprox",
    "lne",
    "lneq",
    "lneqq",
    "lnsim",
    "loang",
    "loarr",
    "lobrk",
    "longleftarrow",
    "longleftrightarrow",
    "longmapsto",
    "longrightarrow",
    "looparrowleft",
    "looparrowright",
    "lopar",
    "lopf",
    "loplus",
    "lotimes",
    "lowast",
    "lowbar",
    "loz",
    "lozenge",
    "lozf",
    "lpar",
    "lparlt",
    "lrarr",
    "lrcorner",
    "lrhar",
    "lrhard",
    "lrm",
    "lrtri",
    "lsaquo",
    "lscr",
    "lsh",
    "lsim",
    "lsime",
    "lsimg",
    "lsqb",
    "lsquo",
    "lsquor",
    "lstrok",
    "lt",
    "ltcc",
    "ltcir",
    "ltdot",
    "lthree",
    "ltimes",
    "ltlarr",
    "ltquest",
    "ltrPar",
    "ltri",
    "ltrie",
    "ltrif",
    "lurdshar",
    "luruhar",
    "lvertneqq",
    "lvnE",
    "mDDot",
    "macr",
    "male",
    "malt",
    "maltese",
    "map",
    "mapsto",
    "mapstodown",
    "mapstoleft",
    "mapstoup",
    "marker",
    "mcomma",
    "mcy",
    "mdash",
    "measuredangle",
    "mfr",
    "mho",
    "micro",
    "mid",
    "midast",
    "midcir",
    "middot",
    "minus",
    "minusb",
    "minusd",
    "minusdu",
    "mlcp",
    "mldr",
    "mnplus",
    "models",
    "mopf",
    "mp",
    "mscr",
    "mstpos",
    "mu",
    "multimap",
    "mumap",
    "nGg",
    "nGt",
    "nGtv",
    "nLeftarrow",
    "nLeftrightarrow",
    "nLl",
    "nLt",
    "nLtv",
    "nRightarrow",
    "nVDash",
    "nVdash",
    "nabla",
    "nacute",
    "nang",
    "nap",
    "napE",
    "napid",
    "napos",
    "napprox",
    "natur",
    "natural",
    "naturals",
    "nbsp",
    "nbump",
    "nbumpe",
    "ncap",
    "ncaron",
    "ncedil",
    "ncong",
    "ncongdot",
    "ncup",
    "ncy",
    "ndash",
    "ne",
    "neArr",
    "nearhk",
    "nearr",
    "nearrow",
    "nedot",
    "nequiv",
    "nesear",
    "nesim",
    "nexist",
    "nexists",
    "nfr",
    "ngE",
    "nge",
    "ngeq",
    "ngeqq",
    "ngeqslant",
    "nges",
    "ngsim",
    "ngt",
    "ngtr",
    "nhArr",
    "nharr",
    "nhpar",
    "ni",
    "nis",
    "nisd",
    "niv",
    "njcy",
    "nlArr",
    "nlE",
    "nlarr",
    "nldr",
    "nle",
    "nleftarrow",
    "nleftrightarrow",
    "nleq",
    "nleqq",
    "nleqslant",
    "nles",
    "nless",
    "nlsim",
    "nlt",
    "nltri",
    "nltrie",
    "nmid",
    "nopf",
    "not",
    "notin",
    "notinE",
    "notindot",
    "notinva",
    "notinvb",
    "notinvc",
    "notni",
    "notniva",
    "notnivb",
    "notnivc",
    "npar",
    "nparallel",
    "nparsl",
    "npart",
    "npolint",
    "npr",
    "nprcue",
    "npre",
    "nprec",
    "npreceq",
    "nrArr",
    "nrarr",
    "nrarrc",
    "nrarrw",
    "nrightarrow",
    "nrtri",
    "nrtrie",
    "nsc",
    "nsccue",
    "nsce",
    "nscr",
    "nshortmid",
    "nshortparallel",
    "nsim",
    "nsime",
    "nsimeq",
    "nsmid",
    "nspar",
    "nsqsube",
    "nsqsupe",
    "nsub",
    "nsubE",
    "nsube",
    "nsubset",
    "nsubseteq",
    "nsubseteqq",
    "nsucc",
    "nsucceq",
    "nsup",
    "nsupE",
    "nsupe",
    "nsupset",
    "nsupseteq",
    "nsupseteqq",
    "ntgl",
    "ntilde",
    "ntlg",
    "ntriangleleft",
    "ntrianglelefteq",
    "ntriangleright",
    "ntrianglerighteq",
    "nu",
    "num",
    "numero",
    "numsp",
    "nvDash",
    "nvHarr",
    "nvap",
    "nvdash",
    "nvge",
    "nvgt",
    "nvinfin",
    "nvlArr",
    "nvle",
    "nvlt",
    "nvltrie",
    "nvrArr",
    "nvrtrie",
    "nvsim",
    "nwArr",
    "nwarhk",
    "nwarr",
    "nwarrow",
    "nwnear",
    "oS",
    "oacute",
    "oast",
    "ocir",
    "ocirc",
    "ocy",
    "odash",
    "odblac",
    "odiv",
    "odot",
    "odsold",
    "oelig",
    "ofcir",
    "ofr",
    "ogon",
    "ograve",
    "ogt",
    "ohbar",
    "ohm",
    "oint",
    "olarr",
    "olcir",
    "olcross",
    "oline",
    "olt",
    "omacr",
    "omega",
    "omicron",
    "omid",
    "ominus",
    "oopf",
    "opar",
    "operp",
    "oplus",
    "or",
    "orarr",
    "ord",
    "order",
    "orderof",
    "ordf",
    "ordm",
    "origof",
    "oror",
    "orslope",
    "orv",
    "oscr",
    "oslash",
    "osol",
    "otilde",
    "otimes",
    "otimesas",
    "ouml",
    "ovbar",
    "par",
    "para",
    "parallel",
    "parsim",
    "parsl",
    "part",
    "pcy",
    "percnt",
    "period",
    "permil",
    "perp",
    "pertenk",
    "pfr",
    "phi",
    "phiv",
    "phmmat",
    "phone",
    "pi",
    "pitchfork",
    "piv",
    "planck",
    "planckh",
    "plankv",
    "plus",
    "plusacir",
    "plusb",
    "pluscir",
    "plusdo",
    "plusdu",
    "pluse",
    "plusmn",
    "plussim",
    "plustwo",
    "pm",
    "pointint",
    "popf",
    "pound",
    "pr",
    "prE",
    "prap",
    "prcue",
    "pre",
    "prec",
    "precapprox",
    "preccurlyeq",
    "preceq",
    "precnapprox",
    "precneqq",
    "precnsim",
    "precsim",
    "prime",
    "primes",
    "prnE",
    "prnap",
    "prnsim",
    "prod",
    "profalar",
    "profline",
    "profsurf",
    "prop",
    "propto",
    "prsim",
    "prurel",
    "pscr",
    "psi",
    "puncsp",
    "qfr",
    "qint",
    "qopf",
    "qprime",
    "qscr",
    "quaternions",
    "quatint",
    "quest",
    "questeq",
    "quot",
    "rAarr",
    "rArr",
    "rAtail",
    "rBarr",
    "rHar",
    "race",
    "racute",
    "radic",
    "raemptyv",
    "rang",
    "rangd",
    "range",
    "rangle",
    "raquo",
    "rarr",
    "rarrap",
    "rarrb",
    "rarrbfs",
    "rarrc",
    "rarrfs",
    "rarrhk",
    "rarrlp",
    "rarrpl",
    "rarrsim",
    "rarrtl",
    "rarrw",
    "ratail",
    "ratio",
    "rationals",
    "rbarr",
    "rbbrk",
    "rbrace",
    "rbrack",
    "rbrke",
    "rbrksld",
    "rbrkslu",
    "rcaron",
    "rcedil",
    "rceil",
    "rcub",
    "rcy",
    "rdca",
    "rdldhar",
    "rdquo",
    "rdquor",
    "rdsh",
    "real",
    "realine",
    "realpart",
    "reals",
    "rect",
    "reg",
    "rfisht",
    "rfloor",
    "rfr",
    "rhard",
    "rharu",
    "rharul",
    "rho",
    "rhov",
    "rightarrow",
    "rightarrowtail",
    "rightharpoondown",
    "rightharpoonup",
    "rightleftarrows",
    "rightleftharpoons",
    "rightrightarrows",
    "rightsquigarrow",
    "rightthreetimes",
    "ring",
    "risingdotseq",
    "rlarr",
    "rlhar",
    "rlm",
    "rmoust",
    "rmoustache",
    "rnmid",
    "roang",
    "roarr",
    "robrk",
    "ropar",
    "ropf",
    "roplus",
    "rotimes",
    "rpar",
    "rpargt",
    "rppolint",
    "rrarr",
    "rsaquo",
    "rscr",
    "rsh",
    "rsqb",
    "rsquo",
    "rsquor",
    "rthree",
    "rtimes",
    "rtri",
    "rtrie",
    "rtrif",
    "rtriltri",
    "ruluhar",
    "rx",
    "sacute",
    "sbquo",
    "sc",
    "scE",
    "scap",
    "scaron",
    "sccue",
    "sce",
    "scedil",
    "scirc",
    "scnE",
    "scnap",
    "scnsim",
    "scpolint",
    "scsim",
    "scy",
    "sdot",
    "sdotb",
    "sdote",
    "seArr",
    "searhk",
    "searr",
    "searrow",
    "sect",
    "semi",
    "seswar",
    "setminus",
    "setmn",
    "sext",
    "sfr",
    "sfrown",
    "sharp",
    "shchcy",
    "shcy",
    "shortmid",
    "shortparallel",
    "shy",
    "sigma",
    "sigmaf",
    "sigmav",
    "sim",
    "simdot",
    "sime",
    "simeq",
    "simg",
    "simgE",
    "siml",
    "simlE",
    "simne",
    "simplus",
    "simrarr",
    "slarr",
    "smallsetminus",
    "smashp",
    "smeparsl",
    "smid",
    "smile",
    "smt",
    "smte",
    "smtes",
    "softcy",
    "sol",
    "solb",
    "solbar",
    "sopf",
    "spades",
    "spadesuit",
    "spar",
    "sqcap",
    "sqcaps",
    "sqcup",
    "sqcups",
    "sqsub",
    "sqsube",
    "sqsubset",
    "sqsubseteq",
    "sqsup",
    "sqsupe",
    "sqsupset",
    "sqsupseteq",
    "squ",
    "square",
    "squarf",
    "squf",
    "srarr",
    "sscr",
    "ssetmn",
    "ssmile",
    "sstarf",
    "star",
    "starf",
    "straightepsilon",
    "straightphi",
    "strns",
    "sub",
    "subE",
    "subdot",
    "sube",
    "subedot",
    "submult",
    "subnE",
    "subne",
    "subplus",
    "subrarr",
    "subset",
    "subseteq",
    "subseteqq",
    "subsetneq",
    "subsetneqq",
    "subsim",
    "subsub",
    "subsup",
    "succ",
    "succapprox",
    "succcurlyeq",
    "succeq",
    "succnapprox",
    "succneqq",
    "succnsim",
    "succsim",
    "sum",
    "sung",
    "sup",
    "sup1",
    "sup2",
    "sup3",
    "supE",
    "supdot",
    "supdsub",
    "supe",
    "supedot",
    "suphsol",
    "suphsub",
    "suplarr",
    "supmult",
    "supnE",
    "supne",
    "supplus",
    "supset",
    "supseteq",
    "supseteqq",
    "supsetneq",
    "supsetneqq",
    "supsim",
    "supsub",
    "supsup",
    "swArr",
    "swarhk",
    "swarr",
    "swarrow",
    "swnwar",
    "szlig",
    "target",
    "tau",
    "tbrk",
    "tcaron",
    "tcedil",
    "tcy",
    "tdot",
    "telrec",
    "tfr",
    "there4",
    "therefore",
    "theta",
    "thetasym",
    "thetav",
    "thickapprox",
    "thicksim",
    "thinsp",
    "thkap",
    "thksim",
    "thorn",
    "tilde",
    "times",
    "timesb",
    "timesbar",
    "timesd",
    "tint",
    "toea",
    "top",
    "topbot",
    "topcir",
    "topf",
    "topfork",
    "tosa",
    "tprime",
    "trade",
    "triangle",
    "triangledown",
    "triangleleft",
    "trianglelefteq",
    "triangleq",
    "triangleright",
    "trianglerighteq",
    "tridot",
    "trie",
    "triminus",
    "triplus",
    "trisb",
    "tritime",
    "trpezium",
    "tscr",
    "tscy",
    "tshcy",
    "tstrok",
    "twixt",
    "twoheadleftarrow",
    "twoheadrightarrow",
    "uArr",
    "uHar",
    "uacute",
    "uarr",
    "ubrcy",
    "ubreve",
    "ucirc",
    "ucy",
    "udarr",
    "udblac",
    "udhar",
    "ufisht",
    "ufr",
    "ugrave",
    "uharl",
    "uharr",
    "uhblk",
    "ulcorn",
    "ulcorner",
    "ulcrop",
    "ultri",
    "umacr",
    "uml",
    "uogon",
    "uopf",
    "uparrow",
    "updownarrow",
    "upharpoonleft",
    "upharpoonright",
    "uplus",
    "upsi",
    "upsih",
    "upsilon",
    "upuparrows",
    "urcorn",
    "urcorner",
    "urcrop",
    "uring",
    "urtri",
    "uscr",
    "utdot",
    "utilde",
    "utri",
    "utrif",
    "uuarr",
    "uuml",
    "uwangle",
    "vArr",
    "vBar",
    "vBarv",
    "vDash",
    "vangrt",
    "varepsilon",
    "varkappa",
    "varnothing",
    "varphi",
    "varpi",
    "varpropto",
    "varr",
    "varrho",
    "varsigma",
    "varsubsetneq",
    "varsubsetneqq",
    "varsupsetneq",
    "varsupsetneqq",
    "vartheta",
    "vartriangleleft",
    "vartriangleright",
    "vcy",
    "vdash",
    "vee",
    "veebar",
    "veeeq",
    "vellip",
    "verbar",
    "vert",
    "vfr",
    "vltri",
    "vnsub",
    "vnsup",
    "vopf",
    "vprop",
    "vrtri",
    "vscr",
    "vsubnE",
    "vsubne",
    "vsupnE",
    "vsupne",
    "vzigzag",
    "wcirc",
    "wedbar",
    "wedge",
    "wedgeq",
    "weierp",
    "wfr",
    "wopf",
    "wp",
    "wr",
    "wreath",
    "wscr",
    "xcap",
    "xcirc",
    "xcup",
    "xdtri",
    "xfr",
    "xhArr",
    "xharr",
    "xi",
    "xlArr",
    "xlarr",
    "xmap",
    "xnis",
    "xodot",
    "xopf",
    "xoplus",
    "xotime",
    "xrArr",
    "xrarr",
    "xscr",
    "xsqcup",
    "xuplus",
    "xutri",
    "xvee",
    "xwedge",
    "yacute",
    "yacy",
    "ycirc",
    "ycy",
    "yen",
    "yfr",
    "yicy",
    "yopf",
    "yscr",
    "yucy",
    "yuml",
    "zacute",
    "zcaron",
    "zcy",
    "zdot",
    "zeetrf",
    "zeta",
    "zfr",
    "zhcy",
    "zigrarr",
    "zopf",
    "zscr",
    "zwj",
    "zwnj",
);

/// Where each name ends in `ENTITY_NAMES`; it starts where the
/// previous one ends.
pub(crate) static ENTITY_NAME_ENDS: [u16; 2125] = [
    5, 8, 14, 20, 25, 28, 31, 37, 42, 47, 50, 55, 59, 72, 77, 81, 87, 93, 97, 106, 110, 116, 119,
    126, 136, 140, 143, 147, 152, 156, 162, 166, 170, 176, 179, 199, 206, 212, 218, 223, 230, 234,
    241, 250, 253, 256, 265, 276, 286, 297, 321, 342, 357, 362, 368, 377, 383, 398, 402, 411, 442,
    447, 451, 454, 460, 462, 470, 474, 478, 482, 488, 492, 497, 503, 506, 509, 514, 517, 533, 547,
    569, 585, 601, 608, 621, 625, 628, 634, 642, 663, 672, 687, 702, 722, 735, 754, 778, 798, 814,
    828, 841, 858, 875, 884, 896, 912, 921, 940, 957, 971, 988, 1006, 1021, 1039, 1046, 1058, 1067,
    1071, 1077, 1080, 1083, 1089, 1095, 1100, 1103, 1107, 1110, 1116, 1123, 1128, 1144, 1164, 1169,
    1173, 1180, 1185, 1195, 1206, 1210, 1214, 1217, 1221, 1227, 1239, 1242, 1245, 1262, 1283, 1287,
    1293, 1303, 1307, 1311, 1313, 1318, 1324, 1330, 1336, 1341, 1344, 1348, 1351, 1353, 1357, 1369,
    1385, 1401, 1415, 1426, 1443, 1455, 1459, 1461, 1467, 1472, 1475, 1480, 1483, 1495, 1499, 1513,
    1517, 1523, 1535, 1544, 1548, 1553, 1557, 1563, 1568, 1571, 1575, 1578, 1584, 1586, 1591, 1601,
    1608, 1611, 1619, 1631, 1645, 1659, 1664, 1668, 1672, 1676, 1682, 1687, 1691, 1696, 1699, 1702,
    1706, 1710, 1716, 1721, 1725, 1729, 1734, 1740, 1743, 1746, 1750, 1754, 1758, 1760, 1766, 1772,
    1776, 1786, 1790, 1796, 1802, 1805, 1821, 1830, 1842, 1861, 1872, 1889, 1906, 1920, 1937, 1946,
    1960, 1975, 1982, 1994, 2007, 2019, 2034, 2051, 2067, 2082, 2094, 2109, 2119, 2132, 2141, 2155,
    2171, 2184, 2195, 2203, 2217, 2226, 2229, 2231, 2241, 2247, 2260, 2278, 2292, 2305, 2323, 2337,
    2341, 2355, 2370, 2374, 2377, 2383, 2385, 2388, 2391, 2402, 2411, 2414, 2423, 2427, 2431, 2433,
    2437, 2443, 2449, 2455, 2458, 2477, 2495, 2512, 2533, 2553, 2567, 2574, 2577, 2584, 2600, 2604,
    2607, 2619, 2628, 2648, 2658, 2666, 2679, 2688, 2698, 2713, 2732, 2749, 2763, 2783, 2798, 2813,
    2825, 2840, 2858, 2878, 2885, 2897, 2911, 2922, 2939, 2951, 2974, 2991, 3002, 3018, 3039, 3056,
    3072, 3091, 3112, 3127, 3147, 3164, 3186, 3195, 3209, 3220, 3236, 3257, 3273, 3284, 3300, 3308,
    3321, 3338, 3351, 3365, 3369, 3375, 3377, 3382, 3388, 3393, 3396, 3402, 3405, 3411, 3416, 3421,
    3428, 3432, 3452, 3466, 3468, 3472, 3478, 3484, 3490, 3494, 3501, 3510, 3521, 3536, 3544, 3547,
    3550, 3553, 3555, 3564, 3577, 3581, 3583, 3591, 3604, 3622, 3635, 3640, 3647, 3657, 3669, 3673,
    3676, 3680, 3683, 3687, 3691, 3696, 3699, 3705, 3709, 3713, 3719, 3725, 3731, 3734, 3736, 3750,
    3768, 3788, 3791, 3794, 3811, 3821, 3834, 3853, 3865, 3883, 3901, 3916, 3934, 3944, 3952, 3965,
    3979, 3992, 4008, 4026, 4043, 4059, 4072, 4088, 4099, 4113, 4123, 4127, 4139, 4150, 4154, 4157,
    4168, 4174, 4178, 4184, 4190, 4192, 4198, 4204, 4209, 4212, 4215, 4229, 4243, 4258, 4270, 4275,
    4286, 4290, 4294, 4300, 4318, 4330, 4347, 4361, 4380, 4391, 4395, 4399, 4402, 4408, 4419, 4427,
    4440, 4458, 4471, 4479, 4482, 4485, 4493, 4506, 4512, 4517, 4522, 4527, 4531, 4534, 4537, 4543,
    4549, 4552, 4555, 4564, 4569, 4579, 4588, 4593, 4603, 4617, 4627, 4631, 4640, 4644, 4650, 4656,
    4660, 4668, 4673, 4679, 4684, 4687, 4693, 4696, 4702, 4707, 4715, 4725, 4737, 4753, 4758, 4767,
    4772, 4776, 4783, 4793, 4809, 4820, 4833, 4838, 4848, 4855, 4866, 4880, 4895, 4899, 4906, 4911,
    4915, 4921, 4925, 4930, 4934, 4937, 4942, 4948, 4951, 4957, 4961, 4972, 4984, 5001, 5014, 5027,
    5030, 5034, 5038, 5044, 5049, 5054, 5057, 5061, 5065, 5068, 5070, 5074, 5078, 5082, 5086, 5090,
    5096, 5101, 5104, 5107, 5111, 5115, 5119, 5123, 5129, 5135, 5138, 5142, 5156, 5160, 5163, 5167,
    5171, 5177, 5183, 5185, 5188, 5191, 5196, 5201, 5204, 5209, 5211, 5214, 5220, 5227, 5232, 5237,
    5242, 5247, 5250, 5253, 5259, 5263, 5271, 5275, 5278, 5282, 5287, 5293, 5301, 5309, 5317, 5325,
    5333, 5341, 5349, 5357, 5362, 5369, 5377, 5383, 5388, 5395, 5400, 5404, 5406, 5409, 5415, 5418,
    5422, 5426, 5432, 5440, 5445, 5449, 5452, 5457, 5464, 5470, 5474, 5482, 5487, 5491, 5499, 5510,
    5519, 5526, 5535, 5541, 5547, 5555, 5559, 5567, 5572, 5575, 5580, 5586, 5593, 5600, 5605, 5611,
    5615, 5619, 5626, 5629, 5635, 5642, 5648, 5655, 5663, 5672, 5680, 5687, 5702, 5715, 5723, 5729,
    5737, 5743, 5755, 5766, 5779, 5796, 5813, 5831, 5836, 5841, 5846, 5851, 5856, 5859, 5866, 5870,
    5874, 5877, 5883, 5889, 5894, 5899, 5904, 5909, 5913, 5918, 5923, 5928, 5933, 5938, 5943, 5948,
    5953, 5957, 5962, 5967, 5972, 5977, 5982, 5987, 5993, 5998, 6003, 6008, 6013, 6017, 6022, 6027,
    6032, 6037, 6045, 6052, 6060, 6065, 6070, 6075, 6080, 6084, 6089, 6094, 6099, 6104, 6109, 6114,
    6120, 6125, 6131, 6135, 6140, 6144, 6149, 6153, 6158, 6166, 6170, 6176, 6180, 6185, 6190, 6196,
    6202, 6205, 6211, 6219, 6225, 6231, 6237, 6241, 6246, 6251, 6256, 6262, 6268, 6273, 6278, 6285,
    6289, 6294, 6301, 6305, 6314, 6317, 6321, 6326, 6335, 6338, 6341, 6345, 6349, 6355, 6370, 6386,
    6394, 6402, 6412, 6423, 6434, 6438, 6446, 6452, 6459, 6464, 6472, 6477, 6483, 6490, 6495, 6501,
    6505, 6511, 6521, 6530, 6534, 6541, 6547, 6551, 6557, 6561, 6567, 6572, 6577, 6581, 6585, 6590,
    6594, 6599, 6604, 6611, 6618, 6623, 6628, 6634, 6641, 6644, 6652, 6658, 6664, 6670, 6675, 6679,
    6685, 6692, 6703, 6714, 6722, 6732, 6738, 6752, 6767, 6772, 6777, 6785, 6790, 6796, 6800, 6804,
    6810, 6816, 6820, 6824, 6829, 6836, 6841, 6847, 6850, 6852, 6859, 6864, 6871, 6874, 6879, 6886,
    6892, 6895, 6900, 6905, 6909, 6916, 6927, 6932, 6935, 6942, 6947, 6950, 6956, 6969, 6975, 6979,
    6985, 6991, 6997, 7001, 7004, 7009, 7017, 7025, 7032, 7041, 7055, 7064, 7078, 7093, 7109, 7117,
    7123, 7129, 7133, 7137, 7141, 7147, 7152, 7156, 7161, 7166, 7171, 7178, 7182, 7190, 7195, 7199,
    7205, 7211, 7217, 7221, 7226, 7232, 7235, 7239, 7241, 7246, 7249, 7251, 7257, 7260, 7266, 7268,
    7276, 7279, 7282, 7288, 7293, 7298, 7306, 7312, 7316, 7322, 7328, 7331, 7335, 7340, 7344, 7348,
    7354, 7359, 7363, 7370, 7375, 7381, 7388, 7393, 7403, 7414, 7420, 7426, 7431, 7438, 7446, 7451,
    7456, 7460, 7465, 7469, 7472, 7475, 7479, 7483, 7487, 7492, 7503, 7515, 7528, 7531, 7537, 7543,
    7548, 7554, 7557, 7562, 7567, 7571, 7576, 7581, 7585, 7589, 7595, 7599, 7604, 7612, 7618, 7624,
    7630, 7636, 7642, 7648, 7654, 7660, 7666, 7672, 7678, 7684, 7690, 7696, 7702, 7707, 7712, 7716,
    7718, 7721, 7727, 7732, 7738, 7741, 7747, 7752, 7755, 7759, 7761, 7764, 7767, 7771, 7779, 7782,
    7787, 7793, 7800, 7808, 7812, 7818, 7821, 7823, 7826, 7831, 7835, 7837, 7840, 7843, 7846, 7849,
    7853, 7861, 7864, 7868, 7873, 7878, 7882, 7887, 7891, 7895, 7900, 7905, 7907, 7911, 7916, 7921,
    7927, 7934, 7943, 7949, 7955, 7964, 7974, 7981, 7987, 7996, 8000, 8004, 8010, 8014, 8020, 8026,
    8030, 8037, 8042, 8046, 8051, 8057, 8066, 8072, 8078, 8081, 8089, 8097, 8102, 8108, 8121, 8135,
    8139, 8145, 8149, 8155, 8161, 8167, 8173, 8179, 8181, 8186, 8189, 8193, 8198, 8201, 8204, 8210,
    8212, 8218, 8223, 8229, 8234, 8239, 8244, 8249, 8257, 8265, 8270, 8274, 8279, 8281, 8287, 8292,
    8300, 8306, 8309, 8315, 8323, 8331, 8339, 8346, 8350, 8355, 8359, 8363, 8368, 8374, 8378, 8382,
    8387, 8394, 8399, 8405, 8410, 8412, 8418, 8423, 8427, 8432, 8435, 8438, 8443, 8447, 8451, 8457,
    8462, 8467, 8473, 8479, 8482, 8485, 8491, 8495, 8499, 8503, 8507, 8512, 8516, 8522, 8527, 8529,
    8532, 8536, 8542, 8550, 8556, 8562, 8566, 8571, 8577, 8580, 8585, 8589, 8594, 8601, 8607, 8613,
    8619, 8625, 8632, 8638, 8641, 8647, 8651, 8656, 8661, 8666, 8672, 8678, 8683, 8690, 8697, 8703,
    8709, 8714, 8718, 8721, 8725, 8730, 8736, 8743, 8751, 8755, 8757, 8766, 8779, 8794, 8807, 8821,
    8835, 8850, 8867, 8886, 8900, 8903, 8906, 8910, 8918, 8921, 8926, 8932, 8939, 8947, 8951, 8957,
    8967, 8974, 8983, 8993, 9000, 9007, 9013, 9019, 9022, 9024, 9027, 9032, 9037, 9043, 9048, 9052,
    9054, 9059, 9067, 9073, 9078, 9084, 9090, 9100, 9103, 9107, 9115, 9118, 9122, 9127, 9132, 9137,
    9142, 9147, 9160, 9178, 9188, 9202, 9215, 9229, 9234, 9238, 9244, 9251, 9257, 9263, 9266, 9273,
    9277, 9281, 9287, 9292, 9300, 9305, 9311, 9314, 9319, 9325, 9329, 9332, 9336, 9341, 9346, 9350,
    9355, 9361, 9367, 9369, 9373, 9378, 9383, 9389, 9395, 9401, 9408, 9414, 9418, 9423, 9428, 9436,
    9443, 9452, 9456, 9461, 9465, 9469, 9473, 9480, 9483, 9489, 9499, 9509, 9517, 9523, 9529, 9532,
    9537, 9550, 9553, 9556, 9561, 9564, 9570, 9576, 9582, 9587, 9593, 9599, 9606, 9610, 9614, 9620,
    9626, 9630, 9632, 9636, 9642, 9644, 9652, 9657, 9660, 9663, 9667, 9677, 9692, 9695, 9698, 9702,
    9713, 9719, 9725, 9730, 9736, 9740, 9743, 9747, 9752, 9757, 9764, 9769, 9776, 9784, 9788, 9793,
    9799, 9803, 9809, 9815, 9820, 9828, 9832, 9835, 9840, 9842, 9847, 9853, 9858, 9865, 9870, 9876,
    9882, 9887, 9893, 9900, 9903, 9906, 9909, 9913, 9918, 9927, 9931, 9936, 9939, 9943, 9948, 9953,
    9958, 9960, 9963, 9967, 9970, 9974, 9979, 9982, 9987, 9991, 9994, 10004, 10019, 10023, 10028,
    10037, 10041, 10046, 10051, 10054, 10059, 10065, 10069, 10073, 10076, 10081, 10087, 10095,
    10102, 10109, 10116, 10121, 10128, 10135, 10142, 10146, 10155, 10161, 10166, 10173, 10176,
    10182, 10186, 10191, 10198, 10203, 10208, 10214, 10220, 10231, 10236, 10242, 10245, 10251,
    10255, 10259, 10268, 10282, 10286, 10291, 10297, 10302, 10307, 10314, 10321, 10325, 10330,
    10335, 10342, 10351, 10361, 10366, 10373, 10377, 10382, 10387, 10394, 10403, 10413, 10417,
    10423, 10427, 10440, 10455, 10469, 10485, 10487, 10490, 10496, 10501, 10507, 10513, 10517,
    10523, 10527, 10531, 10538, 10544, 10548, 10552, 10559, 10565, 10572, 10577, 10582, 10588,
    10593, 10600, 10606, 10608, 10614, 10618, 10622, 10627, 10630, 10635, 10641, 10645, 10649,
    10655, 10660, 10665, 10668, 10672, 10678, 10681, 10686, 10689, 10693, 10698, 10703, 10710,
    10715, 10718, 10723, 10728, 10735, 10739, 10745, 10749, 10753, 10758, 10763, 10765, 10770,
    10773, 10778, 10785, 10789, 10793, 10799, 10803, 10810, 10813, 10817, 10823, 10827, 10833,
    10839, 10847, 10851, 10856, 10859, 10863, 10871, 10877, 10882, 10886, 10889, 10895, 10901,
    10907, 10911, 10918, 10921, 10924, 10928, 10934, 10939, 10941, 10950, 10953, 10959, 10966,
    10972, 10976, 10984, 10989, 10996, 11002, 11008, 11013, 11019, 11026, 11033, 11035, 11043,
    11047, 11052, 11054, 11057, 11061, 11066, 11069, 11073, 11083, 11094, 11100, 11111, 11119,
    11127, 11134, 11139, 11145, 11149, 11154, 11160, 11164, 11172, 11180, 11188, 11192, 11198,
    11203, 11209, 11213, 11216, 11222, 11225, 11229, 11233, 11239, 11243, 11254, 11261, 11266,
    11273, 11277, 11282, 11286, 11292, 11297, 11301, 11305, 11311, 11316, 11324, 11328, 11333,
    11338, 11344, 11349, 11353, 11359, 11364, 11371, 11376, 11382, 11388, 11394, 11400, 11407,
    11413, 11418, 11424, 11429, 11438, 11443, 11448, 11454, 11460, 11465, 11472, 11479, 11485,
    11491, 11496, 11500, 11503, 11507, 11514, 11519, 11525, 11529, 11533, 11540, 11548, 11553,
    11557, 11560, 11566, 11572, 11575, 11580, 11585, 11591, 11594, 11598, 11608, 11622, 11638,
    11652, 11667, 11684, 11700, 11715, 11730, 11734, 11746, 11751, 11756, 11759, 11765, 11775,
    11780, 11785, 11790, 11795, 11800, 11804, 11810, 11817, 11821, 11827, 11835, 11840, 11846,
    11850, 11853, 11857, 11862, 11868, 11874, 11880, 11884, 11889, 11894, 11902, 11909, 11911,
    11917, 11922, 11924, 11927, 11931, 11937, 11942, 11945, 11951, 11956, 11960, 11965, 11971,
    11979, 11984, 11987, 11991, 11996, 12001, 12006, 12012, 12017, 12024, 12028, 12032, 12038,
    12046, 12051, 12055, 12058, 12064, 12069, 12075, 12079, 12087, 12100, 12103, 12108, 12114,
    12120, 12123, 12129, 12133, 12138, 12142, 12147, 12151, 12156, 12161, 12168, 12175, 12180,
    12193, 12199, 12207, 12211, 12216, 12219, 12223, 12228, 12234, 12237, 12241, 12247, 12251,
    12257, 12266, 12270, 12275, 12281, 12286, 12292, 12297, 12303, 12311, 12321, 12326, 12332,
    12340, 12350, 12353, 12359, 12365, 12369, 12374, 12378, 12384, 12390, 12396, 12400, 12405,
    12420, 12431, 12436, 12439, 12443, 12449, 12453, 12460, 12467, 12472, 12477, 12484, 12491,
    12497, 12505, 12514, 12523, 12533, 12539, 12545, 12551, 12555, 12565, 12576, 12582, 12593,
    12601, 12609, 12616, 12619, 12623, 12626, 12630, 12634, 12638, 12642, 12648, 12655, 12659,
    12666, 12673, 12680, 12687, 12694, 12699, 12704, 12711, 12717, 12725, 12734, 12743, 12753,
    12759, 12765, 12771, 12776, 12782, 12787, 12794, 12800, 12805, 12811, 12814, 12818, 12824,
    12830, 12833, 12837, 12843, 12846, 12852, 12861, 12866, 12874, 12880, 12891, 12899, 12905,
    12910, 12916, 12921, 12926, 12931, 12937, 12945, 12951, 12955, 12959, 12962, 12968, 12974,
    12978, 12985, 12989, 12995, 13000, 13008, 13020, 13032, 13046, 13055, 13068, 13083, 13089,
    13093, 13101, 13108, 13113, 13120, 13128, 13132, 13136, 13141, 13147, 13152, 13168, 13185,
    13189, 13193, 13199, 13203, 13208, 13214, 13219, 13222, 13227, 13233, 13238, 13244, 13247,
    13253, 13258, 13263, 13268, 13274, 13282, 13288, 13293, 13298, 13301, 13306, 13310, 13317,
    13328, 13341, 13355, 13360, 13364, 13369, 13376, 13386, 13392, 13400, 13406, 13411, 13416,
    13420, 13425, 13431, 13435, 13440, 13445, 13449, 13456, 13460, 13464, 13469, 13474, 13480,
    13490, 13498, 13508, 13514, 13519, 13528, 13532, 13538, 13546, 13558, 13571, 13583, 13596,
    13604, 13619, 13635, 13638, 13643, 13646, 13652, 13657, 13663, 13669, 13673, 13676, 13681,
    13686, 13691, 13695, 13700, 13705, 13709, 13715, 13721, 13727, 13733, 13740, 13745, 13751,
    13756, 13762, 13768, 13771, 13775, 13777, 13779, 13785, 13789, 13793, 13798, 13802, 13807,
    13810, 13815, 13820, 13822, 13827, 13832, 13836, 13840, 13845, 13849, 13855, 13861, 13866,
    13871, 13875, 13881, 13887, 13892, 13896, 13902, 13908, 13912, 13917, 13920, 13923, 13926,
    13930, 13934, 13938, 13942, 13946, 13952, 13958, 13961, 13965, 13971, 13975, 13978, 13982,
    13989, 13993, 13997, 14000, 14004,
];

/// Each entity's replacement text, in the order of the names, concatenated.
pub(crate) static ENTITY_VALUES: &str = concat!(
    "\u{c6}",           // AElig
    "&",                // AMP
    "\u{c1}",           // Aacute
    "\u{102}",          // Abreve
    "\u{c2}",           // Acirc
    "\u{410}",          // Acy
    "\u{1d504}",        // Afr
    "\u{c0}",           // Agrave
    "\u{391}",          // Alpha
    "\u{100}",          // Amacr
    "\u{2a53}",         // And
    "\u{104}",          // Aogon
    "\u{1d538}",        // Aopf
    "\u{2061}",         // ApplyFunction
    "\u{c5}",           // Aring
    "\u{1d49c}",        // Ascr
    "\u{2254}",         // Assign
    "\u{c3}",           // Atilde
    "\u{c4}",           // Auml
    "\u{2216}",         // Backslash
    "\u{2ae7}",         // Barv
    "\u{2306}",         // Barwed
    "\u{411}",          // Bcy
    "\u{2235}",         // Because
    "\u{212c}",         // Bernoullis
    "\u{392}",          // Beta
    "\u{1d505}",        // Bfr
    "\u{1d539}",        // Bopf
    "\u{2d8}",          // Breve
    "\u{212c}",         // Bscr
    "\u{224e}",         // Bumpeq
    "\u{427}",          // CHcy
    "\u{a9}",           // COPY
    "\u{106}",          // Cacute
    "\u{22d2}",         // Cap
    "\u{2145}",         // CapitalDifferentialD
    "\u{212d}",         // Cayleys
    "\u{10c}",          // Ccaron
    "\u{c7}",           // Ccedil
    "\u{108}",          // Ccirc
    "\u{2230}",         // Cconint
    "\u{10a}",          // Cdot
    "\u{b8}",           // Cedilla
    "\u{b7}",           // CenterDot
    "\u{212d}",         // Cfr
    "\u{3a7}",          // Chi
    "\u{2299}",         // CircleDot
    "\u{2296}",         // CircleMinus
    "\u{2295}",         // CirclePlus
    "\u{2297}",         // CircleTimes
    "\u{2232}",         // ClockwiseContourIntegral
    "\u{201d}",         // CloseCurlyDoubleQuote
    "\u{2019}",         // CloseCurlyQuote
    "\u{2237}",         // Colon
    "\u{2a74}",         // Colone
    "\u{2261}",         // Congruent
    "\u{222f}",         // Conint
    "\u{222e}",         // ContourIntegral
    "\u{2102}",         // Copf
    "\u{2210}",         // Coproduct
    "\u{2233}",         // CounterClockwiseContourIntegral
    "\u{2a2f}",         // Cross
    "\u{1d49e}",        // Cscr
    "\u{22d3}",         // Cup
    "\u{224d}",         // CupCap
    "\u{2145}",         // DD
    "\u{2911}",         // DDotrahd
    "\u{402}",          // DJcy
    "\u{405}",          // DScy
    "\u{40f}",          // DZcy
    "\u{2021}",         // Dagger
    "\u{21a1}",         // Darr
    "\u{2ae4}",         // Dashv
    "\u{10e}",          // Dcaron
    "\u{414}",          // Dcy
    "\u{2207}",         // Del
    "\u{394}",          // Delta
    "\u{1d507}",        // Dfr
    "\u{b4}",           // DiacriticalAcute
    "\u{2d9}",          // DiacriticalDot
    "\u{2dd}",          // DiacriticalDoubleAcute
    "`",                // DiacriticalGrave
    "\u{2dc}",          // DiacriticalTilde
    "\u{22c4}",         // Diamond
    "\u{2146}",         // DifferentialD
    "\u{1d53b}",        // Dopf
    "\u{a8}",           // Dot
    "\u{20dc}",         // DotDot
    "\u{2250}",         // DotEqual
    "\u{222f}",         // DoubleContourIntegral
    "\u{a8}",           // DoubleDot
    "\u{21d3}",         // DoubleDownArrow
    "\u{21d0}",         // DoubleLeftArrow
    "\u{21d4}",         // DoubleLeftRightArrow
    "\u{2ae4}",         // DoubleLeftTee
    "\u{27f8}",         // DoubleLongLeftArrow
    "\u{27fa}",         // DoubleLongLeftRightArrow
    "\u{27f9}",         // DoubleLongRightArrow
    "\u{21d2}",         // DoubleRightArrow
    "\u{22a8}",         // DoubleRightTee
    "\u{21d1}",         // DoubleUpArrow
    "\u{21d5}",         // DoubleUpDownArrow
    "\u{2225}",         // DoubleVerticalBar
    "\u{2193}",         // DownArrow
    "\u{2913}",         // DownArrowBar
    "\u{21f5}",         // DownArrowUpArrow
    "\u{311}",          // DownBreve
    "\u{2950}",         // DownLeftRightVector
    "\u{295e}",         // DownLeftTeeVector
    "\u{21bd}",         // DownLeftVector
    "\u{2956}",         // DownLeftVectorBar
    "\u{295f}",         // DownRightTeeVector
    "\u{21c1}",         // DownRightVector
    "\u{2957}",         // DownRightVectorBar
    "\u{22a4}",         // DownTee
    "\u{21a7}",         // DownTeeArrow
    "\u{21d3}",         // Downarrow
    "\u{1d49f}",        // Dscr
    "\u{110}",          // Dstrok
    "\u{14a}",          // ENG
    "\u{d0}",           // ETH
    "\u{c9}",           // Eacute
    "\u{11a}",          // Ecaron
    "\u{ca}",           // Ecirc
    "\u{42d}",          // Ecy
    "\u{116}",          // Edot
    "\u{1d508}",        // Efr
    "\u{c8}",           // Egrave
    "\u{2208}",         // Element
    "\u{112}",          // Emacr
    "\u{25fb}",         // EmptySmallSquare
    "\u{25ab}",         // EmptyVerySmallSquare
    "\u{118}",          // Eogon
    "\u{1d53c}",        // Eopf
    "\u{395}",          // Epsilon
    "\u{2a75}",         // Equal
    "\u{2242}",         // EqualTilde
    "\u{21cc}",         // Equilibrium
    "\u{2130}",         // Escr
    "\u{2a73}",         // Esim
    "\u{397}",          // Eta
    "\u{cb}",           // Euml
    "\u{2203}",         // Exists
    "\u{2147}",         // ExponentialE
    "\u{424}",          // Fcy
    "\u{1d509}",        // Ffr
    "\u{25fc}",         // FilledSmallSquare
    "\u{25aa}",         // FilledVerySmallSquare
    "\u{1d53d}",        // Fopf
    "\u{2200}",         // ForAll
    "\u{2131}",         // Fouriertrf
    "\u{2131}",         // Fscr
    "\u{403}",          // GJcy
    ">",                // GT
    "\u{393}",          // Gamma
    "\u{3dc}",          // Gammad
    "\u{11e}",          // Gbreve
    "\u{122}",          // Gcedil
    "\u{11c}",          // Gcirc
    "\u{413}",          // Gcy
    "\u{120}",          // Gdot
    "\u{1d50a}",        // Gfr
    "\u{22d9}",         // Gg
    "\u{1d53e}",        // Gopf
    "\u{2265}",         // GreaterEqual
    "\u{22db}",         // GreaterEqualLess
    "\u{2267}",         // GreaterFullEqual
    "\u{2aa2}",         // GreaterGreater
    "\u{2277}",         // GreaterLess
    "\u{2a7e}",         // GreaterSlantEqual
    "\u{2273}",         // GreaterTilde
    "\u{1d4a2}",        // Gscr
    "\u{226b}",         // Gt
    "\u{42a}",          // HARDcy
    "\u{2c7}",          // Hacek
    "^",                // Hat
    "\u{124}",          // Hcirc
    "\u{210c}",         // Hfr
    "\u{210b}",         // HilbertSpace
    "\u{210d}",         // Hopf
    "\u{2500}",         // HorizontalLine
    "\u{210b}",         // Hscr
    "\u{126}",          // Hstrok
    "\u{224e}",         // HumpDownHump
    "\u{224f}",         // HumpEqual
    "\u{415}",          // IEcy
    "\u{132}",          // IJlig
    "\u{401}",          // IOcy
    "\u{cd}",           // Iacute
    "\u{ce}",           // Icirc
    "\u{418}",          // Icy
    "\u{130}",          // Idot
    "\u{2111}",         // Ifr
    "\u{cc}",           // Igrave
    "\u{2111}",         // Im
    "\u{12a}",          // Imacr
    "\u{2148}",         // ImaginaryI
    "\u{21d2}",         // Implies
    "\u{222c}",         // Int
    "\u{222b}",         // Integral
    "\u{22c2}",         // Intersection
    "\u{2063}",         // InvisibleComma
    "\u{2062}",         // InvisibleTimes
    "\u{12e}",          // Iogon
    "\u{1d540}",        // Iopf
    "\u{399}",          // Iota
    "\u{2110}",         // Iscr
    "\u{128}",          // Itilde
    "\u{406}",          // Iukcy
    "\u{cf}",           // Iuml
    "\u{134}",          // Jcirc
    "\u{419}",          // Jcy
    "\u{1d50d}",        // Jfr
    "\u{1d541}",        // Jopf
    "\u{1d4a5}",        // Jscr
    "\u{408}",          // Jsercy
    "\u{404}",          // Jukcy
    "\u{425}",          // KHcy
    "\u{40c}",          // KJcy
    "\u{39a}",          // Kappa
    "\u{136}",          // Kcedil
    "\u{41a}",          // Kcy
    "\u{1d50e}",        // Kfr
    "\u{1d542}",        // Kopf
    "\u{1d4a6}",        // Kscr
    "\u{409}",          // LJcy
    "<",                // LT
    "\u{139}",          // Lacute
    "\u{39b}",          // Lambda
    "\u{27ea}",         // Lang
    "\u{2112}",         // Laplacetrf
    "\u{219e}",         // Larr
    "\u{13d}",          // Lcaron
    "\u{13b}",          // Lcedil
    "\u{41b}",          // Lcy
    "\u{27e8}",         // LeftAngleBracket
    "\u{2190}",         // LeftArrow
    "\u{21e4}",         // LeftArrowBar
    "\u{21c6}",         // LeftArrowRightArrow
    "\u{2308}",         // LeftCeiling
    "\u{27e6}",         // LeftDoubleBracket
    "\u{2961}",         // LeftDownTeeVector
    "\u{21c3}",         // LeftDownVector
    "\u{2959}",         // LeftDownVectorBar
    "\u{230a}",         // LeftFloor
    "\u{2194}",         // LeftRightArrow
    "\u{294e}",         // LeftRightVector
    "\u{22a3}",         // LeftTee
    "\u{21a4}",         // LeftTeeArrow
    "\u{295a}",         // LeftTeeVector
    "\u{22b2}",         // LeftTriangle
    "\u{29cf}",         // LeftTriangleBar
    "\u{22b4}",         // LeftTriangleEqual
    "\u{2951}",         // LeftUpDownVector
    "\u{2960}",         // LeftUpTeeVector
    "\u{21bf}",         // LeftUpVector
    "\u{2958}",         // LeftUpVectorBar
    "\u{21bc}",         // LeftVector
    "\u{2952}",         // LeftVectorBar
    "\u{21d0}",         // Leftarrow
    "\u{21d4}",         // Leftrightarrow
    "\u{22da}",         // LessEqualGreater
    "\u{2266}",         // LessFullEqual
    "\u{2276}",         // LessGreater
    "\u{2aa1}",         // LessLess
    "\u{2a7d}",         // LessSlantEqual
    "\u{2272}",         // LessTilde
    "\u{1d50f}",        // Lfr
    "\u{22d8}",         // Ll
    "\u{21da}",         // Lleftarrow
    "\u{13f}",          // Lmidot
    "\u{27f5}",         // LongLeftArrow
    "\u{27f7}",         // LongLeftRightArrow
    "\u{27f6}",         // LongRightArrow
    "\u{27f8}",         // Longleftarrow
    "\u{27fa}",         // Longleftrightarrow
    "\u{27f9}",         // Longrightarrow
    "\u{1d543}",        // Lopf
    "\u{2199}",         // LowerLeftArrow
    "\u{2198}",         // LowerRightArrow
    "\u{2112}",         // Lscr
    "\u{21b0}",         // Lsh
    "\u{141}",          // Lstrok
    "\u{226a}",         // Lt
    "\u{2905}",         // Map
    "\u{41c}",          // Mcy
    "\u{205f}",         // MediumSpace
    "\u{2133}",         // Mellintrf
    "\u{1d510}",        // Mfr
    "\u{2213}",         // MinusPlus
    "\u{1d544}",        // Mopf
    "\u{2133}",         // Mscr
    "\u{39c}",          // Mu
    "\u{40a}",          // NJcy
    "\u{143}",          // Nacute
    "\u{147}",          // Ncaron
    "\u{145}",          // Ncedil
    "\u{41d}",          // Ncy
    "\u{200b}",         // NegativeMediumSpace
    "\u{200b}",         // NegativeThickSpace
    "\u{200b}",         // NegativeThinSpace
    "\u{200b}",         // NegativeVeryThinSpace
    "\u{226b}",         // NestedGreaterGreater
    "\u{226a}",         // NestedLessLess
    "\u{a}",            // NewLine
    "\u{1d511}",        // Nfr
    "\u{2060}",         // NoBreak
    "\u{a0}",           // NonBreakingSpace
    "\u{2115}",         // Nopf
    "\u{2aec}",         // Not
    "\u{2262}",         // NotCongruent
    "\u{226d}",         // NotCupCap
    "\u{2226}",         // NotDoubleVerticalBar
    "\u{2209}",         // NotElement
    "\u{2260}",         // NotEqual
    "\u{2242}\u{338}",  // NotEqualTilde
    "\u{2204}",         // NotExists
    "\u{226f}",         // NotGreater
    "\u{2271}",         // NotGreaterEqual
    "\u{2267}\u{338}",  // NotGreaterFullEqual
    "\u{226b}\u{338}",  // NotGreaterGreater
    "\u{2279}",         // NotGreaterLess
    "\u{2a7e}\u{338}",  // NotGreaterSlantEqual
    "\u{2275}",         // NotGreaterTilde
    "\u{224e}\u{338}",  // NotHumpDownHump
    "\u{224f}\u{338}",  // NotHumpEqual
    "\u{22ea}",         // NotLeftTriangle
    "\u{29cf}\u{338}",  // NotLeftTriangleBar
    "\u{22ec}",         // NotLeftTriangleEqual
    "\u{226e}",         // NotLess
    "\u{2270}",         // NotLessEqual
    "\u{2278}",         // NotLessGreater
    "\u{226a}\u{338}",  // NotLessLess
    "\u{2a7d}\u{338}",  // NotLessSlantEqual
    "\u{2274}",         // NotLessTilde
    "\u{2aa2}\u{338}",  // NotNestedGreaterGreater
    "\u{2aa1}\u{338}",  // NotNestedLessLess
    "\u{2280}",         // NotPrecedes
    "\u{2aaf}\u{338}",  // NotPrecedesEqual
    "\u{22e0}",         // NotPrecedesSlantEqual
    "\u{220c}",         // NotReverseElement
    "\u{22eb}",         // NotRightTriangle
    "\u{29d0}\u{338}",  // NotRightTriangleBar
    "\u{22ed}",         // NotRightTriangleEqual
    "\u{228f}\u{338}",  // NotSquareSubset
    "\u{22e2}",         // NotSquareSubsetEqual
    "\u{2290}\u{338}",  // NotSquareSuperset
    "\u{22e3}",         // NotSquareSupersetEqual
    "\u{2282}\u{20d2}", // NotSubset
    "\u{2288}",         // NotSubsetEqual
    "\u{2281}",         // NotSucceeds
    "\u{2ab0}\u{338}",  // NotSucceedsEqual
    "\u{22e1}",         // NotSucceedsSlantEqual
    "\u{227f}\u{338}",  // NotSucceedsTilde
    "\u{2283}\u{20d2}", // NotSuperset
    "\u{2289}",         // NotSupersetEqual
    "\u{2241}",         // NotTilde
    "\u{2244}",         // NotTildeEqual
    "\u{2247}",         // NotTildeFullEqual
    "\u{2249}",         // NotTildeTilde
    "\u{2224}",         // NotVerticalBar
    "\u{1d4a9}",        // Nscr
    "\u{d1}",           // Ntilde
    "\u{39d}",          // Nu
    "\u{152}",          // OElig
    "\u{d3}",           // Oacute
    "\u{d4}",           // Ocirc
    "\u{41e}",          // Ocy
    "\u{150}",          // Odblac
    "\u{1d512}",        // Ofr
    "\u{d2}",           // Ograve
    "\u{14c}",          // Omacr
    "\u{3a9}",          // Omega
    "\u{39f}",          // Omicron
    "\u{1d546}",        // Oopf
    "\u{201c}",         // OpenCurlyDoubleQuote
    "\u{2018}",         // OpenCurlyQuote
    "\u{2a54}",         // Or
    "\u{1d4aa}",        // Oscr
    "\u{d8}",           // Oslash
    "\u{d5}",           // Otilde
    "\u{2a37}",         // Otimes
    "\u{d6}",           // Ouml
    "\u{203e}",         // OverBar
    "\u{23de}",         // OverBrace
    "\u{23b4}",         // OverBracket
    "\u{23dc}",         // OverParenthesis
    "\u{2202}",         // PartialD
    "\u{41f}",          // Pcy
    "\u{1d513}",        // Pfr
    "\u{3a6}",          // Phi
    "\u{3a0}",          // Pi
    "\u{b1}",           // PlusMinus
    "\u{210c}",         // Poincareplane
    "\u{2119}",         // Popf
    "\u{2abb}",         // Pr
    "\u{227a}",         // Precedes
    "\u{2aaf}",         // PrecedesEqual
    "\u{227c}",         // PrecedesSlantEqual
    "\u{227e}",         // PrecedesTilde
    "\u{2033}",         // Prime
    "\u{220f}",         // Product
    "\u{2237}",         // Proportion
    "\u{221d}",         // Proportional
    "\u{1d4ab}",        // Pscr
    "\u{3a8}",          // Psi
    "\"",               // QUOT
    "\u{1d514}",        // Qfr
    "\u{211a}",         // Qopf
    "\u{1d4ac}",        // Qscr
    "\u{2910}",         // RBarr
    "\u{ae}",           // REG
    "\u{154}",          // Racute
    "\u{27eb}",         // Rang
    "\u{21a0}",         // Rarr
    "\u{2916}",         // Rarrtl
    "\u{158}",          // Rcaron
    "\u{156}",          // Rcedil
    "\u{420}",          // Rcy
    "\u{211c}",         // Re
    "\u{220b}",         // ReverseElement
    "\u{21cb}",         // ReverseEquilibrium
    "\u{296f}",         // ReverseUpEquilibrium
    "\u{211c}",         // Rfr
    "\u{3a1}",          // Rho
    "\u{27e9}",         // RightAngleBracket
    "\u{2192}",         // RightArrow
    "\u{21e5}",         // RightArrowBar
    "\u{21c4}",         // RightArrowLeftArrow
    "\u{2309}",         // RightCeiling
    "\u{27e7}",         // RightDoubleBracket
    "\u{295d}",         // RightDownTeeVector
    "\u{21c2}",         // RightDownVector
    "\u{2955}",         // RightDownVectorBar
    "\u{230b}",         // RightFloor
    "\u{22a2}",         // RightTee
    "\u{21a6}",         // RightTeeArrow
    "\u{295b}",         // RightTeeVector
    "\u{22b3}",         // RightTriangle
    "\u{29d0}",         // RightTriangleBar
    "\u{22b5}",         // RightTriangleEqual
    "\u{294f}",         // RightUpDownVector
    "\u{295c}",         // RightUpTeeVector
    "\u{21be}",         // RightUpVector
    "\u{2954}",         // RightUpVectorBar
    "\u{21c0}",         // RightVector
    "\u{2953}",         // RightVectorBar
    "\u{21d2}",         // Rightarrow
    "\u{211d}",         // Ropf
    "\u{2970}",         // RoundImplies
    "\u{21db}",         // Rrightarrow
    "\u{211b}",         // Rscr
    "\u{21b1}",         // Rsh
    "\u{29f4}",         // RuleDelayed
    "\u{429}",          // SHCHcy
    "\u{428}",          // SHcy
    "\u{42c}",          // SOFTcy
    "\u{15a}",          // Sacute
    "\u{2abc}",         // Sc
    "\u{160}",          // Scaron
    "\u{15e}",          // Scedil
    "\u{15c}",          // Scirc
    "\u{421}",          // Scy
    "\u{1d516}",        // Sfr
    "\u{2193}",         // ShortDownArrow
    "\u{2190}",         // ShortLeftArrow
    "\u{2192}",         // ShortRightArrow
    "\u{2191}",         // ShortUpArrow
    "\u{3a3}",          // Sigma
    "\u{2218}",         // SmallCircle
    "\u{1d54a}",        // Sopf
    "\u{221a}",         // Sqrt
    "\u{25a1}",         // Square
    "\u{2293}",         // SquareIntersection
    "\u{228f}",         // SquareSubset
    "\u{2291}",         // SquareSubsetEqual
    "\u{2290}",         // SquareSuperset
    "\u{2292}",         // SquareSupersetEqual
    "\u{2294}",         // SquareUnion
    "\u{1d4ae}",        // Sscr
    "\u{22c6}",         // Star
    "\u{22d0}",         // Sub
    "\u{22d0}",         // Subset
    "\u{2286}",         // SubsetEqual
    "\u{227b}",         // Succeeds
    "\u{2ab0}",         // SucceedsEqual
    "\u{227d}",         // SucceedsSlantEqual
    "\u{227f}",         // SucceedsTilde
    "\u{220b}",         // SuchThat
    "\u{2211}",         // Sum
    "\u{22d1}",         // Sup
    "\u{2283}",         // Superset
    "\u{2287}",         // SupersetEqual
    "\u{22d1}",         // Supset
    "\u{de}",           // THORN
    "\u{2122}",         // TRADE
    "\u{40b}",          // TSHcy
    "\u{426}",          // TScy
    "\u{9}",            // Tab
    "\u{3a4}",          // Tau
    "\u{164}",          // Tcaron
    "\u{162}",          // Tcedil
    "\u{422}",          // Tcy
    "\u{1d517}",        // Tfr
    "\u{2234}",         // Therefore
    "\u{398}",          // Theta
    "\u{205f}\u{200a}", // ThickSpace
    "\u{2009}",         // ThinSpace
    "\u{223c}",         // Tilde
    "\u{2243}",         // TildeEqual
    "\u{2245}",         // TildeFullEqual
    "\u{2248}",         // TildeTilde
    "\u{1d54b}",        // Topf
    "\u{20db}",         // TripleDot
    "\u{1d4af}",        // Tscr
    "\u{166}",          // Tstrok
    "\u{da}",           // Uacute
    "\u{219f}",         // Uarr
    "\u{2949}",         // Uarrocir
    "\u{40e}",          // Ubrcy
    "\u{16c}",          // Ubreve
    "\u{db}",           // Ucirc
    "\u{423}",          // Ucy
    "\u{170}",          // Udblac
    "\u{1d518}",        // Ufr
    "\u{d9}",           // Ugrave
    "\u{16a}",          // Umacr
    "_",                // UnderBar
    "\u{23df}",         // UnderBrace
    "\u{23b5}",         // UnderBracket
    "\u{23dd}",         // UnderParenthesis
    "\u{22c3}",         // Union
    "\u{228e}",         // UnionPlus
    "\u{172}",          // Uogon
    "\u{1d54c}",        // Uopf
    "\u{2191}",         // UpArrow
    "\u{2912}",         // UpArrowBar
    "\u{21c5}",         // UpArrowDownArrow
    "\u{2195}",         // UpDownArrow
    "\u{296e}",         // UpEquilibrium
    "\u{22a5}",         // UpTee
    "\u{21a5}",         // UpTeeArrow
    "\u{21d1}",         // Uparrow
    "\u{21d5}",         // Updownarrow
    "\u{2196}",         // UpperLeftArrow
    "\u{2197}",         // UpperRightArrow
    "\u{3d2}",          // Upsi
    "\u{3a5}",          // Upsilon
    "\u{16e}",          // Uring
    "\u{1d4b0}",        // Uscr
    "\u{168}",          // Utilde
    "\u{dc}",           // Uuml
    "\u{22ab}",         // VDash
    "\u{2aeb}",         // Vbar
    "\u{412}",          // Vcy
    "\u{22a9}",         // Vdash
    "\u{2ae6}",         // Vdashl
    "\u{22c1}",         // Vee
    "\u{2016}",         // Verbar
    "\u{2016}",         // Vert
    "\u{2223}",         // VerticalBar
    "|",                // VerticalLine
    "\u{2758}",         // VerticalSeparator
    "\u{2240}",         // VerticalTilde
    "\u{200a}",         // VeryThinSpace
    "\u{1d519}",        // Vfr
    "\u{1d54d}",        // Vopf
    "\u{1d4b1}",        // Vscr
    "\u{22aa}",         // Vvdash
    "\u{174}",          // Wcirc
    "\u{22c0}",         // Wedge
    "\u{1d51a}",        // Wfr
    "\u{1d54e}",        // Wopf
    "\u{1d4b2}",        // Wscr
    "\u{1d51b}",        // Xfr
    "\u{39e}",          // Xi
    "\u{1d54f}",        // Xopf
    "\u{1d4b3}",        // Xscr
    "\u{42f}",          // YAcy
    "\u{407}",          // YIcy
    "\u{42e}",          // YUcy
    "\u{dd}",           // Yacute
    "\u{176}",          // Ycirc
    "\u{42b}",          // Ycy
    "\u{1d51c}",        // Yfr
    "\u{1d550}",        // Yopf
    "\u{1d4b4}",        // Yscr
    "\u{178}",          // Yuml
    "\u{416}",          // ZHcy
    "\u{179}",          // Zacute
    "\u{17d}",          // Zcaron
    "\u{417}",          // Zcy
    "\u{17b}",          // Zdot
    "\u{200b}",         // ZeroWidthSpace
    "\u{396}",          // Zeta
    "\u{2128}",         // Zfr
    "\u{2124}",         // Zopf
    "\u{1d4b5}",        // Zscr
    "\u{e1}",           // aacute
    "\u{103}",          // abreve
    "\u{223e}",         // ac
    "\u{223e}\u{333}",  // acE
    "\u{223f}",         // acd
    "\u{e2}",           // acirc
    "\u{b4}",           // acute
    "\u{430}",          // acy
    "\u{e6}",           // aelig
    "\u{2061}",         // af
    "\u{1d51e}",        // afr
    "\u{e0}",           // agrave
    "\u{2135}",         // alefsym
    "\u{2135}",         // aleph
    "\u{3b1}",          // alpha
    "\u{101}",          // amacr
    "\u{2a3f}",         // amalg
    "&",                // amp
    "\u{2227}",         // and
    "\u{2a55}",         // andand
    "\u{2a5c}",         // andd
    "\u{2a58}",         // andslope
    "\u{2a5a}",         // andv
    "\u{2220}",         // ang
    "\u{29a4}",         // ange
    "\u{2220}",         // angle
    "\u{2221}",         // angmsd
    "\u{29a8}",         // angmsdaa
    "\u{29a9}",         // angmsdab
    "\u{29aa}",         // angmsdac
    "\u{29ab}",         // angmsdad
    "\u{29ac}",         // angmsdae
    "\u{29ad}",         // angmsdaf
    "\u{29ae}",         // angmsdag
    "\u{29af}",         // angmsdah
    "\u{221f}",         // angrt
    "\u{22be}",         // angrtvb
    "\u{299d}",         // angrtvbd
    "\u{2222}",         // angsph
    "\u{c5}",           // angst
    "\u{237c}",         // angzarr
    "\u{105}",          // aogon
    "\u{1d552}",        // aopf
    "\u{2248}",         // ap
    "\u{2a70}",         // apE
    "\u{2a6f}",         // apacir
    "\u{224a}",         // ape
    "\u{224b}",         // apid
    "'",                // apos
    "\u{2248}",         // approx
    "\u{224a}",         // approxeq
    "\u{e5}",           // aring
    "\u{1d4b6}",        // ascr
    "*",                // ast
    "\u{2248}",         // asymp
    "\u{224d}",         // asympeq
    "\u{e3}",           // atilde
    "\u{e4}",           // auml
    "\u{2233}",         // awconint
    "\u{2a11}",         // awint
    "\u{2aed}",         // bNot
    "\u{224c}",         // backcong
    "\u{3f6}",          // backepsilon
    "\u{2035}",         // backprime
    "\u{223d}",         // backsim
    "\u{22cd}",         // backsimeq
    "\u{22bd}",         // barvee
    "\u{2305}",         // barwed
    "\u{2305}",         // barwedge
    "\u{23b5}",         // bbrk
    "\u{23b6}",         // bbrktbrk
    "\u{224c}",         // bcong
    "\u{431}",          // bcy
    "\u{201e}",         // bdquo
    "\u{2235}",         // becaus
    "\u{2235}",         // because
    "\u{29b0}",         // bemptyv
    "\u{3f6}",          // bepsi
    "\u{212c}",         // bernou
    "\u{3b2}",          // beta
    "\u{2136}",         // beth
    "\u{226c}",         // between
    "\u{1d51f}",        // bfr
    "\u{22c2}",         // bigcap
    "\u{25ef}",         // bigcirc
    "\u{22c3}",         // bigcup
    "\u{2a00}",         // bigodot
    "\u{2a01}",         // bigoplus
    "\u{2a02}",         // bigotimes
    "\u{2a06}",         // bigsqcup
    "\u{2605}",         // bigstar
    "\u{25bd}",         // bigtriangledown
    "\u{25b3}",         // bigtriangleup
    "\u{2a04}",         // biguplus
    "\u{22c1}",         // bigvee
    "\u{22c0}",         // bigwedge
    "\u{290d}",         // bkarow
    "\u{29eb}",         // blacklozenge
    "\u{25aa}",         // blacksquare
    "\u{25b4}",         // blacktriangle
    "\u{25be}",         // blacktriangledown
    "\u{25c2}",         // blacktriangleleft
    "\u{25b8}",         // blacktriangleright
    "\u{2423}",         // blank
    "\u{2592}",         // blk12
    "\u{2591}",         // blk14
    "\u{2593}",         // blk34
    "\u{2588}",         // block
    "=\u{20e5}",        // bne
    "\u{2261}\u{20e5}", // bnequiv
    "\u{2310}",         // bnot
    "\u{1d553}",        // bopf
    "\u{22a5}",         // bot
    "\u{22a5}",         // bottom
    "\u{22c8}",         // bowtie
    "\u{2557}",         // boxDL
    "\u{2554}",         // boxDR
    "\u{2556}",         // boxDl
    "\u{2553}",         // boxDr
    "\u{2550}",         // boxH
    "\u{2566}",         // boxHD
    "\u{2569}",         // boxHU
    "\u{2564}",         // boxHd
    "\u{2567}",         // boxHu
    "\u{255d}",         // boxUL
    "\u{255a}",         // boxUR
    "\u{255c}",         // boxUl
    "\u{2559}",         // boxUr
    "\u{2551}",         // boxV
    "\u{256c}",         // boxVH
    "\u{2563}",         // boxVL
    "\u{2560}",         // boxVR
    "\u{256b}",         // boxVh
    "\u{2562}",         // boxVl
    "\u{255f}",         // boxVr
    "\u{29c9}",         // boxbox
    "\u{2555}",         // boxdL
    "\u{2552}",         // boxdR
    "\u{2510}",         // boxdl
    "\u{250c}",         // boxdr
    "\u{2500}",         // boxh
    "\u{2565}",         // boxhD
    "\u{2568}",         // boxhU
    "\u{252c}",         // boxhd
    "\u{2534}",         // boxhu
    "\u{229f}",         // boxminus
    "\u{229e}",         // boxplus
    "\u{22a0}",         // boxtimes
    "\u{255b}",         // boxuL
    "\u{2558}",         // boxuR
    "\u{2518}",         // boxul
    "\u{2514}",         // boxur
    "\u{2502}",         // boxv
    "\u{256a}",         // boxvH
    "\u{2561}",         // boxvL
    "\u{255e}",         // boxvR
    "\u{253c}",         // boxvh
    "\u{2524}",         // boxvl
    "\u{251c}",         // boxvr
    "\u{2035}",         // bprime
    "\u{2d8}",          // breve
    "\u{a6}",           // brvbar
    "\u{1d4b7}",        // bscr
    "\u{204f}",         // bsemi
    "\u{223d}",         // bsim
    "\u{22cd}",         // bsime
    "\\",               // bsol
    "\u{29c5}",         // bsolb
    "\u{27c8}",         // bsolhsub
    "\u{2022}",         // bull
    "\u{2022}",         // bullet
    "\u{224e}",         // bump
    "\u{2aae}",         // bumpE
    "\u{224f}",         // bumpe
    "\u{224f}",         // bumpeq
    "\u{107}",          // cacute
    "\u{2229}",         // cap
    "\u{2a44}",         // capand
    "\u{2a49}",         // capbrcup
    "\u{2a4b}",         // capcap
    "\u{2a47}",         // capcup
    "\u{2a40}",         // capdot
    "\u{2229}\u{fe00}", // caps
    "\u{2041}",         // caret
    "\u{2c7}",          // caron
    "\u{2a4d}",         // ccaps
    "\u{10d}",          // ccaron
    "\u{e7}",           // ccedil
    "\u{109}",          // ccirc
    "\u{2a4c}",         // ccups
    "\u{2a50}",         // ccupssm
    "\u{10b}",          // cdot
    "\u{b8}",           // cedil
    "\u{29b2}",         // cemptyv
    "\u{a2}",           // cent
    "\u{b7}",           // centerdot
    "\u{1d520}",        // cfr
    "\u{447}",          // chcy
    "\u{2713}",         // check
    "\u{2713}",         // checkmark
    "\u{3c7}",          // chi
    "\u{25cb}",         // cir
    "\u{29c3}",         // cirE
    "\u{2c6}",          // circ
    "\u{2257}",         // circeq
    "\u{21ba}",         // circlearrowleft
    "\u{21bb}",         // circlearrowright
    "\u{ae}",           // circledR
    "\u{24c8}",         // circledS
    "\u{229b}",         // circledast
    "\u{229a}",         // circledcirc
    "\u{229d}",         // circleddash
    "\u{2257}",         // cire
    "\u{2a10}",         // cirfnint
    "\u{2aef}",         // cirmid
    "\u{29c2}",         // cirscir
    "\u{2663}",         // clubs
    "\u{2663}",         // clubsuit
    ":",                // colon
    "\u{2254}",         // colone
    "\u{2254}",         // coloneq
    ",",                // comma
    "@",                // commat
    "\u{2201}",         // comp
    "\u{2218}",         // compfn
    "\u{2201}",         // complement
    "\u{2102}",         // complexes
    "\u{2245}",         // cong
    "\u{2a6d}",         // congdot
    "\u{222e}",         // conint
    "\u{1d554}",        // copf
    "\u{2210}",         // coprod
    "\u{a9}",           // copy
    "\u{2117}",         // copysr
    "\u{21b5}",         // crarr
    "\u{2717}",         // cross
    "\u{1d4b8}",        // cscr
    "\u{2acf}",         // csub
    "\u{2ad1}",         // csube
    "\u{2ad0}",         // csup
    "\u{2ad2}",         // csupe
    "\u{22ef}",         // ctdot
    "\u{2938}",         // cudarrl
    "\u{2935}",         // cudarrr
    "\u{22de}",         // cuepr
    "\u{22df}",         // cuesc
    "\u{21b6}",         // cularr
    "\u{293d}",         // cularrp
    "\u{222a}",         // cup
    "\u{2a48}",         // cupbrcap
    "\u{2a46}",         // cupcap
    "\u{2a4a}",         // cupcup
    "\u{228d}",         // cupdot
    "\u{2a45}",         // cupor
    "\u{222a}\u{fe00}", // cups
    "\u{21b7}",         // curarr
    "\u{293c}",         // curarrm
    "\u{22de}",         // curlyeqprec
    "\u{22df}",         // curlyeqsucc
    "\u{22ce}",         // curlyvee
    "\u{22cf}",         // curlywedge
    "\u{a4}",           // curren
    "\u{21b6}",         // curvearrowleft
    "\u{21b7}",         // curvearrowright
    "\u{22ce}",         // cuvee
    "\u{22cf}",         // cuwed
    "\u{2232}",         // cwconint
    "\u{2231}",         // cwint
    "\u{232d}",         // cylcty
    "\u{21d3}",         // dArr
    "\u{2965}",         // dHar
    "\u{2020}",         // dagger
    "\u{2138}",         // daleth
    "\u{2193}",         // darr
    "\u{2010}",         // dash
    "\u{22a3}",         // dashv
    "\u{290f}",         // dbkarow
    "\u{2dd}",          // dblac
    "\u{10f}",          // dcaron
    "\u{434}",          // dcy
    "\u{2146}",         // dd
    "\u{2021}",         // ddagger
    "\u{21ca}",         // ddarr
    "\u{2a77}",         // ddotseq
    "\u{b0}",           // deg
    "\u{3b4}",          // delta
    "\u{29b1}",         // demptyv
    "\u{297f}",         // dfisht
    "\u{1d521}",        // dfr
    "\u{21c3}",         // dharl
    "\u{21c2}",         // dharr
    "\u{22c4}",         // diam
    "\u{22c4}",         // diamond
    "\u{2666}",         // diamondsuit
    "\u{2666}",         // diams
    "\u{a8}",           // die
    "\u{3dd}",          // digamma
    "\u{22f2}",         // disin
    "\u{f7}",           // div
    "\u{f7}",           // divide
    "\u{22c7}",         // divideontimes
    "\u{22c7}",         // divonx
    "\u{452}",          // djcy
    "\u{231e}",         // dlcorn
    "\u{230d}",         // dlcrop
    "$",                // dollar
    "\u{1d555}",        // dopf
    "\u{2d9}",          // dot
    "\u{2250}",         // doteq
    "\u{2251}",         // doteqdot
    "\u{2238}",         // dotminus
    "\u{2214}",         // dotplus
    "\u{22a1}",         // dotsquare
    "\u{2306}",         // doublebarwedge
    "\u{2193}",         // downarrow
    "\u{21ca}",         // downdownarrows
    "\u{21c3}",         // downharpoonleft
    "\u{21c2}",         // downharpoonright
    "\u{2910}",         // drbkarow
    "\u{231f}",         // drcorn
    "\u{230c}",         // drcrop
    "\u{1d4b9}",        // dscr
    "\u{455}",          // dscy
    "\u{29f6}",         // dsol
    "\u{111}",          // dstrok
    "\u{22f1}",         // dtdot
    "\u{25bf}",         // dtri
    "\u{25be}",         // dtrif
    "\u{21f5}",         // duarr
    "\u{296f}",         // duhar
    "\u{29a6}",         // dwangle
    "\u{45f}",          // dzcy
    "\u{27ff}",         // dzigrarr
    "\u{2a77}",         // eDDot
    "\u{2251}",         // eDot
    "\u{e9}",           // eacute
    "\u{2a6e}",         // easter
    "\u{11b}",          // ecaron
    "\u{2256}",         // ecir
    "\u{ea}",           // ecirc
    "\u{2255}",         // ecolon
    "\u{44d}",          // ecy
    "\u{117}",          // edot
    "\u{2147}",         // ee
    "\u{2252}",         // efDot
    "\u{1d522}",        // efr
    "\u{2a9a}",         // eg
    "\u{e8}",           // egrave
    "\u{2a96}",         // egs
    "\u{2a98}",         // egsdot
    "\u{2a99}",         // el
    "\u{23e7}",         // elinters
    "\u{2113}",         // ell
    "\u{2a95}",         // els
    "\u{2a97}",         // elsdot
    "\u{113}",          // emacr
    "\u{2205}",         // empty
    "\u{2205}",         // emptyset
    "\u{2205}",         // emptyv
    "\u{2003}",         // emsp
    "\u{2004}",         // emsp13
    "\u{2005}",         // emsp14
    "\u{14b}",          // eng
    "\u{2002}",         // ensp
    "\u{119}",          // eogon
    "\u{1d556}",        // eopf
    "\u{22d5}",         // epar
    "\u{29e3}",         // eparsl
    "\u{2a71}",         // eplus
    "\u{3b5}",          // epsi
    "\u{3b5}",          // epsilon
    "\u{3f5}",          // epsiv
    "\u{2256}",         // eqcirc
    "\u{2255}",         // eqcolon
    "\u{2242}",         // eqsim
    "\u{2a96}",         // eqslantgtr
    "\u{2a95}",         // eqslantless
    "=",                // equals
    "\u{225f}",         // equest
    "\u{2261}",         // equiv
    "\u{2a78}",         // equivDD
    "\u{29e5}",         // eqvparsl
    "\u{2253}",         // erDot
    "\u{2971}",         // erarr
    "\u{212f}",         // escr
    "\u{2250}",         // esdot
    "\u{2242}",         // esim
    "\u{3b7}",          // eta
    "\u{f0}",           // eth
    "\u{eb}",           // euml
    "\u{20ac}",         // euro
    "!",                // excl
    "\u{2203}",         // exist
    "\u{2130}",         // expectation
    "\u{2147}",         // exponentiale
    "\u{2252}",         // fallingdotseq
    "\u{444}",          // fcy
    "\u{2640}",         // female
    "\u{fb03}",         // ffilig
    "\u{fb00}",         // fflig
    "\u{fb04}",         // ffllig
    "\u{1d523}",        // ffr
    "\u{fb01}",         // filig
    "fj",               // fjlig
    "\u{266d}",         // flat
    "\u{fb02}",         // fllig
    "\u{25b1}",         // fltns
    "\u{192}",          // fnof
    "\u{1d557}",        // fopf
    "\u{2200}",         // forall
    "\u{22d4}",         // fork
    "\u{2ad9}",         // forkv
    "\u{2a0d}",         // fpartint
    "\u{bd}",           // frac12
    "\u{2153}",         // frac13
    "\u{bc}",           // frac14
    "\u{2155}",         // frac15
    "\u{2159}",         // frac16
    "\u{215b}",         // frac18
    "\u{2154}",         // frac23
    "\u{2156}",         // frac25
    "\u{be}",           // frac34
    "\u{2157}",         // frac35
    "\u{215c}",         // frac38
    "\u{2158}",         // frac45
    "\u{215a}",         // frac56
    "\u{215d}",         // frac58
    "\u{215e}",         // frac78
    "\u{2044}",         // frasl
    "\u{2322}",         // frown
    "\u{1d4bb}",        // fscr
    "\u{2267}",         // gE
    "\u{2a8c}",         // gEl
    "\u{1f5}",          // gacute
    "\u{3b3}",          // gamma
    "\u{3dd}",          // gammad
    "\u{2a86}",         // gap
    "\u{11f}",          // gbreve
    "\u{11d}",          // gcirc
    "\u{433}",          // gcy
    "\u{121}",          // gdot
    "\u{2265}",         // ge
    "\u{22db}",         // gel
    "\u{2265}",         // geq
    "\u{2267}",         // geqq
    "\u{2a7e}",         // geqslant
    "\u{2a7e}",         // ges
    "\u{2aa9}",         // gescc
    "\u{2a80}",         // gesdot
    "\u{2a82}",         // gesdoto
    "\u{2a84}",         // gesdotol
    "\u{22db}\u{fe00}", // gesl
    "\u{2a94}",         // gesles
    "\u{1d524}",        // gfr
    "\u{226b}",         // gg
    "\u{22d9}",         // ggg
    "\u{2137}",         // gimel
    "\u{453}",          // gjcy
    "\u{2277}",         // gl
    "\u{2a92}",         // glE
    "\u{2aa5}",         // gla
    "\u{2aa4}",         // glj
    "\u{2269}",         // gnE
    "\u{2a8a}",         // gnap
    "\u{2a8a}",         // gnapprox
    "\u{2a88}",         // gne
    "\u{2a88}",         // gneq
    "\u{2269}",         // gneqq
    "\u{22e7}",         // gnsim
    "\u{1d558}",        // gopf
    "`",                // grave
    "\u{210a}",         // gscr
    "\u{2273}",         // gsim
    "\u{2a8e}",         // gsime
    "\u{2a90}",         // gsiml
    ">",                // gt
    "\u{2aa7}",         // gtcc
    "\u{2a7a}",         // gtcir
    "\u{22d7}",         // gtdot
    "\u{2995}",         // gtlPar
    "\u{2a7c}",         // gtquest
    "\u{2a86}",         // gtrapprox
    "\u{2978}",         // gtrarr
    "\u{22d7}",         // gtrdot
    "\u{22db}",         // gtreqless
    "\u{2a8c}",         // gtreqqless
    "\u{2277}",         // gtrless
    "\u{2273}",         // gtrsim
    "\u{2269}\u{fe00}", // gvertneqq
    "\u{2269}\u{fe00}", // gvnE
    "\u{21d4}",         // hArr
    "\u{200a}",         // hairsp
    "\u{bd}",           // half
    "\u{210b}",         // hamilt
    "\u{44a}",          // hardcy
    "\u{2194}",         // harr
    "\u{2948}",         // harrcir
    "\u{21ad}",         // harrw
    "\u{210f}",         // hbar
    "\u{125}",          // hcirc
    "\u{2665}",         // hearts
    "\u{2665}",         // heartsuit
    "\u{2026}",         // hellip
    "\u{22b9}",         // hercon
    "\u{1d525}",        // hfr
    "\u{2925}",         // hksearow
    "\u{2926}",         // hkswarow
    "\u{21ff}",         // hoarr
    "\u{223b}",         // homtht
    "\u{21a9}",         // hookleftarrow
    "\u{21aa}",         // hookrightarrow
    "\u{1d559}",        // hopf
    "\u{2015}",         // horbar
    "\u{1d4bd}",        // hscr
    "\u{210f}",         // hslash
    "\u{127}",          // hstrok
    "\u{2043}",         // hybull
    "\u{2010}",         // hyphen
    "\u{ed}",           // iacute
    "\u{2063}",         // ic
    "\u{ee}",           // icirc
    "\u{438}",          // icy
    "\u{435}",          // iecy
    "\u{a1}",           // iexcl
    "\u{21d4}",         // iff
    "\u{1d526}",        // ifr
    "\u{ec}",           // igrave
    "\u{2148}",         // ii
    "\u{2a0c}",         // iiiint
    "\u{222d}",         // iiint
    "\u{29dc}",         // iinfin
    "\u{2129}",         // iiota
    "\u{133}",          // ijlig
    "\u{12b}",          // imacr
    "\u{2111}",         // image
    "\u{2110}",         // imagline
    "\u{2111}",         // imagpart
    "\u{131}",          // imath
    "\u{22b7}",         // imof
    "\u{1b5}",          // imped
    "\u{2208}",         // in
    "\u{2105}",         // incare
    "\u{221e}",         // infin
    "\u{29dd}",         // infintie
    "\u{131}",          // inodot
    "\u{222b}",         // int
    "\u{22ba}",         // intcal
    "\u{2124}",         // integers
    "\u{22ba}",         // intercal
    "\u{2a17}",         // intlarhk
    "\u{2a3c}",         // intprod
    "\u{451}",          // iocy
    "\u{12f}",          // iogon
    "\u{1d55a}",        // iopf
    "\u{3b9}",          // iota
    "\u{2a3c}",         // iprod
    "\u{bf}",           // iquest
    "\u{1d4be}",        // iscr
    "\u{2208}",         // isin
    "\u{22f9}",         // isinE
    "\u{22f5}",         // isindot
    "\u{22f4}",         // isins
    "\u{22f3}",         // isinsv
    "\u{2208}",         // isinv
    "\u{2062}",         // it
    "\u{129}",          // itilde
    "\u{456}",          // iukcy
    "\u{ef}",           // iuml
    "\u{135}",          // jcirc
    "\u{439}",          // jcy
    "\u{1d527}",        // jfr
    "\u{237}",          // jmath
    "\u{1d55b}",        // jopf
    "\u{1d4bf}",        // jscr
    "\u{458}",          // jsercy
    "\u{454}",          // jukcy
    "\u{3ba}",          // kappa
    "\u{3f0}",          // kappav
    "\u{137}",          // kcedil
    "\u{43a}",          // kcy
    "\u{1d528}",        // kfr
    "\u{138}",          // kgreen
    "\u{445}",          // khcy
    "\u{45c}",          // kjcy
    "\u{1d55c}",        // kopf
    "\u{1d4c0}",        // kscr
    "\u{21da}",         // lAarr
    "\u{21d0}",         // lArr
    "\u{291b}",         // lAtail
    "\u{290e}",         // lBarr
    "\u{2266}",         // lE
    "\u{2a8b}",         // lEg
    "\u{2962}",         // lHar
    "\u{13a}",          // lacute
    "\u{29b4}",         // laemptyv
    "\u{2112}",         // lagran
    "\u{3bb}",          // lambda
    "\u{27e8}",         // lang
    "\u{2991}",         // langd
    "\u{27e8}",         // langle
    "\u{2a85}",         // lap
    "\u{ab}",           // laquo
    "\u{2190}",         // larr
    "\u{21e4}",         // larrb
    "\u{291f}",         // larrbfs
    "\u{291d}",         // larrfs
    "\u{21a9}",         // larrhk
    "\u{21ab}",         // larrlp
    "\u{2939}",         // larrpl
    "\u{2973}",         // larrsim
    "\u{21a2}",         // larrtl
    "\u{2aab}",         // lat
    "\u{2919}",         // latail
    "\u{2aad}",         // late
    "\u{2aad}\u{fe00}", // lates
    "\u{290c}",         // lbarr
    "\u{2772}",         // lbbrk
    "{",                // lbrace
    "[",                // lbrack
    "\u{298b}",         // lbrke
    "\u{298f}",         // lbrksld
    "\u{298d}",         // lbrkslu
    "\u{13e}",          // lcaron
    "\u{13c}",          // lcedil
    "\u{2308}",         // lceil
    "{",                // lcub
    "\u{43b}",          // lcy
    "\u{2936}",         // ldca
    "\u{201c}",         // ldquo
    "\u{201e}",         // ldquor
    "\u{2967}",         // ldrdhar
    "\u{294b}",         // ldrushar
    "\u{21b2}",         // ldsh
    "\u{2264}",         // le
    "\u{2190}",         // leftarrow
    "\u{21a2}",         // leftarrowtail
    "\u{21bd}",         // leftharpoondown
    "\u{21bc}",         // leftharpoonup
    "\u{21c7}",         // leftleftarrows
    "\u{2194}",         // leftrightarrow
    "\u{21c6}",         // leftrightarrows
    "\u{21cb}",         // leftrightharpoons
    "\u{21ad}",         // leftrightsquigarrow
    "\u{22cb}",         // leftthreetimes
    "\u{22da}",         // leg
    "\u{2264}",         // leq
    "\u{2266}",         // leqq
    "\u{2a7d}",         // leqslant
    "\u{2a7d}",         // les
    "\u{2aa8}",         // lescc
    "\u{2a7f}",         // lesdot
    "\u{2a81}",         // lesdoto
    "\u{2a83}",         // lesdotor
    "\u{22da}\u{fe00}", // lesg
    "\u{2a93}",         // lesges
    "\u{2a85}",         // lessapprox
    "\u{22d6}",         // lessdot
    "\u{22da}",         // lesseqgtr
    "\u{2a8b}",         // lesseqqgtr
    "\u{2276}",         // lessgtr
    "\u{2272}",         // lesssim
    "\u{297c}",         // lfisht
    "\u{230a}",         // lfloor
    "\u{1d529}",        // lfr
    "\u{2276}",         // lg
    "\u{2a91}",         // lgE
    "\u{21bd}",         // lhard
    "\u{21bc}",         // lharu
    "\u{296a}",         // lharul
    "\u{2584}",         // lhblk
    "\u{459}",          // ljcy
    "\u{226a}",         // ll
    "\u{21c7}",         // llarr
    "\u{231e}",         // llcorner
    "\u{296b}",         // llhard
    "\u{25fa}",         // lltri
    "\u{140}",          // lmidot
    "\u{23b0}",         // lmoust
    "\u{23b0}",         // lmoustache
    "\u{2268}",         // lnE
    "\u{2a89}",         // lnap
    "\u{2a89}",         // lnapprox
    "\u{2a87}",         // lne
    "\u{2a87}",         // lneq
    "\u{2268}",         // lneqq
    "\u{22e6}",         // lnsim
    "\u{27ec}",         // loang
    "\u{21fd}",         // loarr
    "\u{27e6}",         // lobrk
    "\u{27f5}",         // longleftarrow
    "\u{27f7}",         // longleftrightarrow
    "\u{27fc}",         // longmapsto
    "\u{27f6}",         // longrightarrow
    "\u{21ab}",         // looparrowleft
    "\u{21ac}",         // looparrowright
    "\u{2985}",         // lopar
    "\u{1d55d}",        // lopf
    "\u{2a2d}",         // loplus
    "\u{2a34}",         // lotimes
    "\u{2217}",         // lowast
    "_",                // lowbar
    "\u{25ca}",         // loz
    "\u{25ca}",         // lozenge
    "\u{29eb}",         // lozf
    "(",                // lpar
    "\u{2993}",         // lparlt
    "\u{21c6}",         // lrarr
    "\u{231f}",         // lrcorner
    "\u{21cb}",         // lrhar
    "\u{296d}",         // lrhard
    "\u{200e}",         // lrm
    "\u{22bf}",         // lrtri
    "\u{2039}",         // lsaquo
    "\u{1d4c1}",        // lscr
    "\u{21b0}",         // lsh
    "\u{2272}",         // lsim
    "\u{2a8d}",         // lsime
    "\u{2a8f}",         // lsimg
    "[",                // lsqb
    "\u{2018}",         // lsquo
    "\u{201a}",         // lsquor
    "\u{142}",          // lstrok
    "<",                // lt
    "\u{2aa6}",         // ltcc
    "\u{2a79}",         // ltcir
    "\u{22d6}",         // ltdot
    "\u{22cb}",         // lthree
    "\u{22c9}",         // ltimes
    "\u{2976}",         // ltlarr
    "\u{2a7b}",         // ltquest
    "\u{2996}",         // ltrPar
    "\u{25c3}",         // ltri
    "\u{22b4}",         // ltrie
    "\u{25c2}",         // ltrif
    "\u{294a}",         // lurdshar
    "\u{2966}",         // luruhar
    "\u{2268}\u{fe00}", // lvertneqq
    "\u{2268}\u{fe00}", // lvnE
    "\u{223a}",         // mDDot
    "\u{af}",           // macr
    "\u{2642}",         // male
    "\u{2720}",         // malt
    "\u{2720}",         // maltese
    "\u{21a6}",         // map
    "\u{21a6}",         // mapsto
    "\u{21a7}",         // mapstodown
    "\u{21a4}",         // mapstoleft
    "\u{21a5}",         // mapstoup
    "\u{25ae}",         // marker
    "\u{2a29}",         // mcomma
    "\u{43c}",          // mcy
    "\u{2014}",         // mdash
    "\u{2221}",         // measuredangle
    "\u{1d52a}",        // mfr
    "\u{2127}",         // mho
    "\u{b5}",           // micro
    "\u{2223}",         // mid
    "*",                // midast
    "\u{2af0}",         // midcir
    "\u{b7}",           // middot
    "\u{2212}",         // minus
    "\u{229f}",         // minusb
    "\u{2238}",         // minusd
    "\u{2a2a}",         // minusdu
    "\u{2adb}",         // mlcp
    "\u{2026}",         // mldr
    "\u{2213}",         // mnplus
    "\u{22a7}",         // models
    "\u{1d55e}",        // mopf
    "\u{2213}",         // mp
    "\u{1d4c2}",        // mscr
    "\u{223e}",         // mstpos
    "\u{3bc}",          // mu
    "\u{22b8}",         // multimap
    "\u{22b8}",         // mumap
    "\u{22d9}\u{338}",  // nGg
    "\u{226b}\u{20d2}", // nGt
    "\u{226b}\u{338}",  // nGtv
    "\u{21cd}",         // nLeftarrow
    "\u{21ce}",         // nLeftrightarrow
    "\u{22d8}\u{338}",  // nLl
    "\u{226a}\u{20d2}", // nLt
    "\u{226a}\u{338}",  // nLtv
    "\u{21cf}",         // nRightarrow
    "\u{22af}",         // nVDash
    "\u{22ae}",         // nVdash
    "\u{2207}",         // nabla
    "\u{144}",          // nacute
    "\u{2220}\u{20d2}", // nang
    "\u{2249}",         // nap
    "\u{2a70}\u{338}",  // napE
    "\u{224b}\u{338}",  // napid
    "\u{149}",          // napos
    "\u{2249}",         // napprox
    "\u{266e}",         // natur
    "\u{266e}",         // natural
    "\u{2115}",         // naturals
    "\u{a0}",           // nbsp
    "\u{224e}\u{338}",  // nbump
    "\u{224f}\u{338}",  // nbumpe
    "\u{2a43}",         // ncap
    "\u{148}",          // ncaron
    "\u{146}",          // ncedil
    "\u{2247}",         // ncong
    "\u{2a6d}\u{338}",  // ncongdot
    "\u{2a42}",         // ncup
    "\u{43d}",          // ncy
    "\u{2013}",         // ndash
    "\u{2260}",         // ne
    "\u{21d7}",         // neArr
    "\u{2924}",         // nearhk
    "\u{2197}",         // nearr
    "\u{2197}",         // nearrow
    "\u{2250}\u{338}",  // nedot
    "\u{2262}",         // nequiv
    "\u{2928}",         // nesear
    "\u{2242}\u{338}",  // nesim
    "\u{2204}",         // nexist
    "\u{2204}",         // nexists
    "\u{1d52b}",        // nfr
    "\u{2267}\u{338}",  // ngE
    "\u{2271}",         // nge
    "\u{2271}",         // ngeq
    "\u{2267}\u{338}",  // ngeqq
    "\u{2a7e}\u{338}",  // ngeqslant
    "\u{2a7e}\u{338}",  // nges
    "\u{2275}",         // ngsim
    "\u{226f}",         // ngt
    "\u{226f}",         // ngtr
    "\u{21ce}",         // nhArr
    "\u{21ae}",         // nharr
    "\u{2af2}",         // nhpar
    "\u{220b}",         // ni
    "\u{22fc}",         // nis
    "\u{22fa}",         // nisd
    "\u{220b}",         // niv
    "\u{45a}",          // njcy
    "\u{21cd}",         // nlArr
    "\u{2266}\u{338}",  // nlE
    "\u{219a}",         // nlarr
    "\u{2025}",         // nldr
    "\u{2270}",         // nle
    "\u{219a}",         // nleftarrow
    "\u{21ae}",         // nleftrightarrow
    "\u{2270}",         // nleq
    "\u{2266}\u{338}",  // nleqq
    "\u{2a7d}\u{338}",  // nleqslant
    "\u{2a7d}\u{338}",  // nles
    "\u{226e}",         // nless
    "\u{2274}",         // nlsim
    "\u{226e}",         // nlt
    "\u{22ea}",         // nltri
    "\u{22ec}",         // nltrie
    "\u{2224}",         // nmid
    "\u{1d55f}",        // nopf
    "\u{ac}",           // not
    "\u{2209}",         // notin
    "\u{22f9}\u{338}",  // notinE
    "\u{22f5}\u{338}",  // notindot
    "\u{2209}",         // notinva
    "\u{22f7}",         // notinvb
    "\u{22f6}",         // notinvc
    "\u{220c}",         // notni
    "\u{220c}",         // notniva
    "\u{22fe}",         // notnivb
    "\u{22fd}",         // notnivc
    "\u{2226}",         // npar
    "\u{2226}",         // nparallel
    "\u{2afd}\u{20e5}", // nparsl
    "\u{2202}\u{338}",  // npart
    "\u{2a14}",         // npolint
    "\u{2280}",         // npr
    "\u{22e0}",         // nprcue
    "\u{2aaf}\u{338}",  // npre
    "\u{2280}",         // nprec
    "\u{2aaf}\u{338}",  // npreceq
    "\u{21cf}",         // nrArr
    "\u{219b}",         // nrarr
    "\u{2933}\u{338}",  // nrarrc
    "\u{219d}\u{338}",  // nrarrw
    "\u{219b}",         // nrightarrow
    "\u{22eb}",         // nrtri
    "\u{22ed}",         // nrtrie
    "\u{2281}",         // nsc
    "\u{22e1}",         // nsccue
    "\u{2ab0}\u{338}",  // nsce
    "\u{1d4c3}",        // nscr
    "\u{2224}",         // nshortmid
    "\u{2226}",         // nshortparallel
    "\u{2241}",         // nsim
    "\u{2244}",         // nsime
    "\u{2244}",         // nsimeq
    "\u{2224}",         // nsmid
    "\u{2226}",         // nspar
    "\u{22e2}",         // nsqsube
    "\u{22e3}",         // nsqsupe
    "\u{2284}",         // nsub
    "\u{2ac5}\u{338}",  // nsubE
    "\u{2288}",         // nsube
    "\u{2282}\u{20d2}", // nsubset
    "\u{2288}",         // nsubseteq
    "\u{2ac5}\u{338}",  // nsubseteqq
    "\u{2281}",         // nsucc
    "\u{2ab0}\u{338}",  // nsucceq
    "\u{2285}",         // nsup
    "\u{2ac6}\u{338}",  // nsupE
    "\u{2289}",         // nsupe
    "\u{2283}\u{20d2}", // nsupset
    "\u{2289}",         // nsupseteq
    "\u{2ac6}\u{338}",  // nsupseteqq
    "\u{2279}",         // ntgl
    "\u{f1}",           // ntilde
    "\u{2278}",         // ntlg
    "\u{22ea}",         // ntriangleleft
    "\u{22ec}",         // ntrianglelefteq
    "\u{22eb}",         // ntriangleright
    "\u{22ed}",         // ntrianglerighteq
    "\u{3bd}",          // nu
    "#",                // num
    "\u{2116}",         // numero
    "\u{2007}",         // numsp
    "\u{22ad}",         // nvDash
    "\u{2904}",         // nvHarr
    "\u{224d}\u{20d2}", // nvap
    "\u{22ac}",         // nvdash
    "\u{2265}\u{20d2}", // nvge
    ">\u{20d2}",        // nvgt
    "\u{29de}",         // nvinfin
    "\u{2902}",         // nvlArr
    "\u{2264}\u{20d2}", // nvle
    "<\u{20d2}",        // nvlt
    "\u{22b4}\u{20d2}", // nvltrie
    "\u{2903}",         // nvrArr
    "\u{22b5}\u{20d2}", // nvrtrie
    "\u{223c}\u{20d2}", // nvsim
    "\u{21d6}",         // nwArr
    "\u{2923}",         // nwarhk
    "\u{2196}",         // nwarr
    "\u{2196}",         // nwarrow
    "\u{2927}",         // nwnear
    "\u{24c8}",         // oS
    "\u{f3}",           // oacute
    "\u{229b}",         // oast
    "\u{229a}",         // ocir
    "\u{f4}",           // ocirc
    "\u{43e}",          // ocy
    "\u{229d}",         // odash
    "\u{151}",          // odblac
    "\u{2a38}",         // odiv
    "\u{2299}",         // odot
    "\u{29bc}",         // odsold
    "\u{153}",          // oelig
    "\u{29bf}",         // ofcir
    "\u{1d52c}",        // ofr
    "\u{2db}",          // ogon
    "\u{f2}",           // ograve
    "\u{29c1}",         // ogt
    "\u{29b5}",         // ohbar
    "\u{3a9}",          // ohm
    "\u{222e}",         // oint
    "\u{21ba}",         // olarr
    "\u{29be}",         // olcir
    "\u{29bb}",         // olcross
    "\u{203e}",         // oline
    "\u{29c0}",         // olt
    "\u{14d}",          // omacr
    "\u{3c9}",          // omega
    "\u{3bf}",          // omicron
    "\u{29b6}",         // omid
    "\u{2296}",         // ominus
    "\u{1d560}",        // oopf
    "\u{29b7}",         // opar
    "\u{29b9}",         // operp
    "\u{2295}",         // oplus
    "\u{2228}",         // or
    "\u{21bb}",         // orarr
    "\u{2a5d}",         // ord
    "\u{2134}",         // order
    "\u{2134}",         // orderof
    "\u{aa}",           // ordf
    "\u{ba}",           // ordm
    "\u{22b6}",         // origof
    "\u{2a56}",         // oror
    "\u{2a57}",         // orslope
    "\u{2a5b}",         // orv
    "\u{2134}",         // oscr
    "\u{f8}",           // oslash
    "\u{2298}",         // osol
    "\u{f5}",           // otilde
    "\u{2297}",         // otimes
    "\u{2a36}",         // otimesas
    "\u{f6}",           // ouml
    "\u{233d}",         // ovbar
    "\u{2225}",         // par
    "\u{b6}",           // para
    "\u{2225}",         // parallel
    "\u{2af3}",         // parsim
    "\u{2afd}",         // parsl
    "\u{2202}",         // part
    "\u{43f}",          // pcy
    "%",                // percnt
    ".",                // period
    "\u{2030}",         // permil
    "\u{22a5}",         // perp
    "\u{2031}",         // pertenk
    "\u{1d52d}",        // pfr
    "\u{3c6}",          // phi
    "\u{3d5}",          // phiv
    "\u{2133}",         // phmmat
    "\u{260e}",         // phone
    "\u{3c0}",          // pi
    "\u{22d4}",         // pitchfork
    "\u{3d6}",          // piv
    "\u{210f}",         // planck
    "\u{210e}",         // planckh
    "\u{210f}",         // plankv
    "+",                // plus
    "\u{2a23}",         // plusacir
    "\u{229e}",         // plusb
    "\u{2a22}",         // pluscir
    "\u{2214}",         // plusdo
    "\u{2a25}",         // plusdu
    "\u{2a72}",         // pluse
    "\u{b1}",           // plusmn
    "\u{2a26}",         // plussim
    "\u{2a27}",         // plustwo
    "\u{b1}",           // pm
    "\u{2a15}",         // pointint
    "\u{1d561}",        // popf
    "\u{a3}",           // pound
    "\u{227a}",         // pr
    "\u{2ab3}",         // prE
    "\u{2ab7}",         // prap
    "\u{227c}",         // prcue
    "\u{2aaf}",         // pre
    "\u{227a}",         // prec
    "\u{2ab7}",         // precapprox
    "\u{227c}",         // preccurlyeq
    "\u{2aaf}",         // preceq
    "\u{2ab9}",         // precnapprox
    "\u{2ab5}",         // precneqq
    "\u{22e8}",         // precnsim
    "\u{227e}",         // precsim
    "\u{2032}",         // prime
    "\u{2119}",         // primes
    "\u{2ab5}",         // prnE
    "\u{2ab9}",         // prnap
    "\u{22e8}",         // prnsim
    "\u{220f}",         // prod
    "\u{232e}",         // profalar
    "\u{2312}",         // profline
    "\u{2313}",         // profsurf
    "\u{221d}",         // prop
    "\u{221d}",         // propto
    "\u{227e}",         // prsim
    "\u{22b0}",         // prurel
    "\u{1d4c5}",        // pscr
    "\u{3c8}",          // psi
    "\u{2008}",         // puncsp
    "\u{1d52e}",        // qfr
    "\u{2a0c}",         // qint
    "\u{1d562}",        // qopf
    "\u{2057}",         // qprime
    "\u{1d4c6}",        // qscr
    "\u{210d}",         // quaternions
    "\u{2a16}",         // quatint
    "?",                // quest
    "\u{225f}",         // questeq
    "\"",               // quot
    "\u{21db}",         // rAarr
    "\u{21d2}",         // rArr
    "\u{291c}",         // rAtail
    "\u{290f}",         // rBarr
    "\u{2964}",         // rHar
    "\u{223d}\u{331}",  // race
    "\u{155}",          // racute
    "\u{221a}",         // radic
    "\u{29b3}",         // raemptyv
    "\u{27e9}",         // rang
    "\u{2992}",         // rangd
    "\u{29a5}",         // range
    "\u{27e9}",         // rangle
    "\u{bb}",           // raquo
    "\u{2192}",         // rarr
    "\u{2975}",         // rarrap
    "\u{21e5}",         // rarrb
    "\u{2920}",         // rarrbfs
    "\u{2933}",         // rarrc
    "\u{291e}",         // rarrfs
    "\u{21aa}",         // rarrhk
    "\u{21ac}",         // rarrlp
    "\u{2945}",         // rarrpl
    "\u{2974}",         // rarrsim
    "\u{21a3}",         // rarrtl
    "\u{219d}",         // rarrw
    "\u{291a}",         // ratail
    "\u{2236}",         // ratio
    "\u{211a}",         // rationals
    "\u{290d}",         // rbarr
    "\u{2773}",         // rbbrk
    "}",                // rbrace
    "]",                // rbrack
    "\u{298c}",         // rbrke
    "\u{298e}",         // rbrksld
    "\u{2990}",         // rbrkslu
    "\u{159}",          // rcaron
    "\u{157}",          // rcedil
    "\u{2309}",         // rceil
    "}",                // rcub
    "\u{440}",          // rcy
    "\u{2937}",         // rdca
    "\u{2969}",         // rdldhar
    "\u{201d}",         // rdquo
    "\u{201d}",         // rdquor
    "\u{21b3}",         // rdsh
    "\u{211c}",         // real
    "\u{211b}",         // realine
    "\u{211c}",         // realpart
    "\u{211d}",         // reals
    "\u{25ad}",         // rect
    "\u{ae}",           // reg
    "\u{297d}",         // rfisht
    "\u{230b}",         // rfloor
    "\u{1d52f}",        // rfr
    "\u{21c1}",         // rhard
    "\u{21c0}",         // rharu
    "\u{296c}",         // rharul
    "\u{3c1}",          // rho
    "\u{3f1}",          // rhov
    "\u{2192}",         // rightarrow
    "\u{21a3}",         // rightarrowtail
    "\u{21c1}",         // rightharpoondown
    "\u{21c0}",         // rightharpoonup
    "\u{21c4}",         // rightleftarrows
    "\u{21cc}",         // rightleftharpoons
    "\u{21c9}",         // rightrightarrows
    "\u{219d}",         // rightsquigarrow
    "\u{22cc}",         // rightthreetimes
    "\u{2da}",          // ring
    "\u{2253}",         // risingdotseq
    "\u{21c4}",         // rlarr
    "\u{21cc}",         // rlhar
    "\u{200f}",         // rlm
    "\u{23b1}",         // rmoust
    "\u{23b1}",         // rmoustache
    "\u{2aee}",         // rnmid
    "\u{27ed}",         // roang
    "\u{21fe}",         // roarr
    "\u{27e7}",         // robrk
    "\u{2986}",         // ropar
    "\u{1d563}",        // ropf
    "\u{2a2e}",         // roplus
    "\u{2a35}",         // rotimes
    ")",                // rpar
    "\u{2994}",         // rpargt
    "\u{2a12}",         // rppolint
    "\u{21c9}",         // rrarr
    "\u{203a}",         // rsaquo
    "\u{1d4c7}",        // rscr
    "\u{21b1}",         // rsh
    "]",                // rsqb
    "\u{2019}",         // rsquo
    "\u{2019}",         // rsquor
    "\u{22cc}",         // rthree
    "\u{22ca}",         // rtimes
    "\u{25b9}",         // rtri
    "\u{22b5}",         // rtrie
    "\u{25b8}",         // rtrif
    "\u{29ce}",         // rtriltri
    "\u{2968}",         // ruluhar
    "\u{211e}",         // rx
    "\u{15b}",          // sacute
    "\u{201a}",         // sbquo
    "\u{227b}",         // sc
    "\u{2ab4}",         // scE
    "\u{2ab8}",         // scap
    "\u{161}",          // scaron
    "\u{227d}",         // sccue
    "\u{2ab0}",         // sce
    "\u{15f}",          // scedil
    "\u{15d}",          // scirc
    "\u{2ab6}",         // scnE
    "\u{2aba}",         // scnap
    "\u{22e9}",         // scnsim
    "\u{2a13}",         // scpolint
    "\u{227f}",         // scsim
    "\u{441}",          // scy
    "\u{22c5}",         // sdot
    "\u{22a1}",         // sdotb
    "\u{2a66}",         // sdote
    "\u{21d8}",         // seArr
    "\u{2925}",         // searhk
    "\u{2198}",         // searr
    "\u{2198}",         // searrow
    "\u{a7}",           // sect
    ";",                // semi
    "\u{2929}",         // seswar
    "\u{2216}",         // setminus
    "\u{2216}",         // setmn
    "\u{2736}",         // sext
    "\u{1d530}",        // sfr
    "\u{2322}",         // sfrown
    "\u{266f}",         // sharp
    "\u{449}",          // shchcy
    "\u{448}",          // shcy
    "\u{2223}",         // shortmid
    "\u{2225}",         // shortparallel
    "\u{ad}",           // shy
    "\u{3c3}",          // sigma
    "\u{3c2}",          // sigmaf
    "\u{3c2}",          // sigmav
    "\u{223c}",         // sim
    "\u{2a6a}",         // simdot
    "\u{2243}",         // sime
    "\u{2243}",         // simeq
    "\u{2a9e}",         // simg
    "\u{2aa0}",         // simgE
    "\u{2a9d}",         // siml
    "\u{2a9f}",         // simlE
    "\u{2246}",         // simne
    "\u{2a24}",         // simplus
    "\u{2972}",         // simrarr
    "\u{2190}",         // slarr
    "\u{2216}",         // smallsetminus
    "\u{2a33}",         // smashp
    "\u{29e4}",         // smeparsl
    "\u{2223}",         // smid
    "\u{2323}",         // smile
    "\u{2aaa}",         // smt
    "\u{2aac}",         // smte
    "\u{2aac}\u{fe00}", // smtes
    "\u{44c}",          // softcy
    "/",                // sol
    "\u{29c4}",         // solb
    "\u{233f}",         // solbar
    "\u{1d564}",        // sopf
    "\u{2660}",         // spades
    "\u{2660}",         // spadesuit
    "\u{2225}",         // spar
    "\u{2293}",         // sqcap
    "\u{2293}\u{fe00}", // sqcaps
    "\u{2294}",         // sqcup
    "\u{2294}\u{fe00}", // sqcups
    "\u{228f}",         // sqsub
    "\u{2291}",         // sqsube
    "\u{228f}",         // sqsubset
    "\u{2291}",         // sqsubseteq
    "\u{2290}",         // sqsup
    "\u{2292}",         // sqsupe
    "\u{2290}",         // sqsupset
    "\u{2292}",         // sqsupseteq
    "\u{25a1}",         // squ
    "\u{25a1}",         // square
    "\u{25aa}",         // squarf
    "\u{25aa}",         // squf
    "\u{2192}",         // srarr
    "\u{1d4c8}",        // sscr
    "\u{2216}",         // ssetmn
    "\u{2323}",         // ssmile
    "\u{22c6}",         // sstarf
    "\u{2606}",         // star
    "\u{2605}",         // starf
    "\u{3f5}",          // straightepsilon
    "\u{3d5}",          // straightphi
    "\u{af}",           // strns
    "\u{2282}",         // sub
    "\u{2ac5}",         // subE
    "\u{2abd}",         // subdot
    "\u{2286}",         // sube
    "\u{2ac3}",         // subedot
    "\u{2ac1}",         // submult
    "\u{2acb}",         // subnE
    "\u{228a}",         // subne
    "\u{2abf}",         // subplus
    "\u{2979}",         // subrarr
    "\u{2282}",         // subset
    "\u{2286}",         // subseteq
    "\u{2ac5}",         // subseteqq
    "\u{228a}",         // subsetneq
    "\u{2acb}",         // subsetneqq
    "\u{2ac7}",         // subsim
    "\u{2ad5}",         // subsub
    "\u{2ad3}",         // subsup
    "\u{227b}",         // succ
    "\u{2ab8}",         // succapprox
    "\u{227d}",         // succcurlyeq
    "\u{2ab0}",         // succeq
    "\u{2aba}",         // succnapprox
    "\u{2ab6}",         // succneqq
    "\u{22e9}",         // succnsim
    "\u{227f}",         // succsim
    "\u{2211}",         // sum
    "\u{266a}",         // sung
    "\u{2283}",         // sup
    "\u{b9}",           // sup1
    "\u{b2}",           // sup2
    "\u{b3}",           // sup3
    "\u{2ac6}",         // supE
    "\u{2abe}",         // supdot
    "\u{2ad8}",         // supdsub
    "\u{2287}",         // supe
    "\u{2ac4}",         // supedot
    "\u{27c9}",         // suphsol
    "\u{2ad7}",         // suphsub
    "\u{297b}",         // suplarr
    "\u{2ac2}",         // supmult
    "\u{2acc}",         // supnE
    "\u{228b}",         // supne
    "\u{2ac0}",         // supplus
    "\u{2283}",         // supset
    "\u{2287}",         // supseteq
    "\u{2ac6}",         // supseteqq
    "\u{228b}",         // supsetneq
    "\u{2acc}",         // supsetneqq
    "\u{2ac8}",         // supsim
    "\u{2ad4}",         // supsub
    "\u{2ad6}",         // supsup
    "\u{21d9}",         // swArr
    "\u{2926}",         // swarhk
    "\u{2199}",         // swarr
    "\u{2199}",         // swarrow
    "\u{292a}",         // swnwar
    "\u{df}",           // szlig
    "\u{2316}",         // target
    "\u{3c4}",          // tau
    "\u{23b4}",         // tbrk
    "\u{165}",          // tcaron
    "\u{163}",          // tcedil
    "\u{442}",          // tcy
    "\u{20db}",         // tdot
    "\u{2315}",         // telrec
    "\u{1d531}",        // tfr
    "\u{2234}",         // there4
    "\u{2234}",         // therefore
    "\u{3b8}",          // theta
    "\u{3d1}",          // thetasym
    "\u{3d1}",          // thetav
    "\u{2248}",         // thickapprox
    "\u{223c}",         // thicksim
    "\u{2009}",         // thinsp
    "\u{2248}",         // thkap
    "\u{223c}",         // thksim
    "\u{fe}",           // thorn
    "\u{2dc}",          // tilde
    "\u{d7}",           // times
    "\u{22a0}",         // timesb
    "\u{2a31}",         // timesbar
    "\u{2a30}",         // timesd
    "\u{222d}",         // tint
    "\u{2928}",         // toea
    "\u{22a4}",         // top
    "\u{2336}",         // topbot
    "\u{2af1}",         // topcir
    "\u{1d565}",        // topf
    "\u{2ada}",         // topfork
    "\u{2929}",         // tosa
    "\u{2034}",         // tprime
    "\u{2122}",         // trade
    "\u{25b5}",         // triangle
    "\u{25bf}",         // triangledown
    "\u{25c3}",         // triangleleft
    "\u{22b4}",         // trianglelefteq
    "\u{225c}",         // triangleq
    "\u{25b9}",         // triangleright
    "\u{22b5}",         // trianglerighteq
    "\u{25ec}",         // tridot
    "\u{225c}",         // trie
    "\u{2a3a}",         // triminus
    "\u{2a39}",         // triplus
    "\u{29cd}",         // trisb
    "\u{2a3b}",         // tritime
    "\u{23e2}",         // trpezium
    "\u{1d4c9}",        // tscr
    "\u{446}",          // tscy
    "\u{45b}",          // tshcy
    "\u{167}",          // tstrok
    "\u{226c}",         // twixt
    "\u{219e}",         // twoheadleftarrow
    "\u{21a0}",         // twoheadrightarrow
    "\u{21d1}",         // uArr
    "\u{2963}",         // uHar
    "\u{fa}",           // uacute
    "\u{2191}",         // uarr
    "\u{45e}",          // ubrcy
    "\u{16d}",          // ubreve
    "\u{fb}",           // ucirc
    "\u{443}",          // ucy
    "\u{21c5}",         // udarr
    "\u{171}",          // udblac
    "\u{296e}",         // udhar
    "\u{297e}",         // ufisht
    "\u{1d532}",        // ufr
    "\u{f9}",           // ugrave
    "\u{21bf}",         // uharl
    "\u{21be}",         // uharr
    "\u{2580}",         // uhblk
    "\u{231c}",         // ulcorn
    "\u{231c}",         // ulcorner
    "\u{230f}",         // ulcrop
    "\u{25f8}",         // ultri
    "\u{16b}",          // umacr
    "\u{a8}",           // uml
    "\u{173}",          // uogon
    "\u{1d566}",        // uopf
    "\u{2191}",         // uparrow
    "\u{2195}",         // updownarrow
    "\u{21bf}",         // upharpoonleft
    "\u{21be}",         // upharpoonright
    "\u{228e}",         // uplus
    "\u{3c5}",          // upsi
    "\u{3d2}",          // upsih
    "\u{3c5}",          // upsilon
    "\u{21c8}",         // upuparrows
    "\u{231d}",         // urcorn
    "\u{231d}",         // urcorner
    "\u{230e}",         // urcrop
    "\u{16f}",          // uring
    "\u{25f9}",         // urtri
    "\u{1d4ca}",        // uscr
    "\u{22f0}",         // utdot
    "\u{169}",          // utilde
    "\u{25b5}",         // utri
    "\u{25b4}",         // utrif
    "\u{21c8}",         // uuarr
    "\u{fc}",           // uuml
    "\u{29a7}",         // uwangle
    "\u{21d5}",         // vArr
    "\u{2ae8}",         // vBar
    "\u{2ae9}",         // vBarv
    "\u{22a8}",         // vDash
    "\u{299c}",         // vangrt
    "\u{3f5}",          // varepsilon
    "\u{3f0}",          // varkappa
    "\u{2205}",         // varnothing
    "\u{3d5}",          // varphi
    "\u{3d6}",          // varpi
    "\u{221d}",         // varpropto
    "\u{2195}",         // varr
    "\u{3f1}",          // varrho
    "\u{3c2}",          // varsigma
    "\u{228a}\u{fe00}", // varsubsetneq
    "\u{2acb}\u{fe00}", // varsubsetneqq
    "\u{228b}\u{fe00}", // varsupsetneq
    "\u{2acc}\u{fe00}", // varsupsetneqq
    "\u{3d1}",          // vartheta
    "\u{22b2}",         // vartriangleleft
    "\u{22b3}",         // vartriangleright
    "\u{432}",          // vcy
    "\u{22a2}",         // vdash
    "\u{2228}",         // vee
    "\u{22bb}",         // veebar
    "\u{225a}",         // veeeq
    "\u{22ee}",         // vellip
    "|",                // verbar
    "|",                // vert
    "\u{1d533}",        // vfr
    "\u{22b2}",         // vltri
    "\u{2282}\u{20d2}", // vnsub
    "\u{2283}\u{20d2}", // vnsup
    "\u{1d567}",        // vopf
    "\u{221d}",         // vprop
    "\u{22b3}",         // vrtri
    "\u{1d4cb}",        // vscr
    "\u{2acb}\u{fe00}", // vsubnE
    "\u{228a}\u{fe00}", // vsubne
    "\u{2acc}\u{fe00}", // vsupnE
    "\u{228b}\u{fe00}", // vsupne
    "\u{299a}",         // vzigzag
    "\u{175}",          // wcirc
    "\u{2a5f}",         // wedbar
    "\u{2227}",         // wedge
    "\u{2259}",         // wedgeq
    "\u{2118}",         // weierp
    "\u{1d534}",        // wfr
    "\u{1d568}",        // wopf
    "\u{2118}",         // wp
    "\u{2240}",         // wr
    "\u{2240}",         // wreath
    "\u{1d4cc}",        // wscr
    "\u{22c2}",         // xcap
    "\u{25ef}",         // xcirc
    "\u{22c3}",         // xcup
    "\u{25bd}",         // xdtri
    "\u{1d535}",        // xfr
    "\u{27fa}",         // xhArr
    "\u{27f7}",         // xharr
    "\u{3be}",          // xi
    "\u{27f8}",         // xlArr
    "\u{27f5}",         // xlarr
    "\u{27fc}",         // xmap
    "\u{22fb}",         // xnis
    "\u{2a00}",         // xodot
    "\u{1d569}",        // xopf
    "\u{2a01}",         // xoplus
    "\u{2a02}",         // xotime
    "\u{27f9}",         // xrArr
    "\u{27f6}",         // xrarr
    "\u{1d4cd}",        // xscr
    "\u{2a06}",         // xsqcup
    "\u{2a04}",         // xuplus
    "\u{25b3}",         // xutri
    "\u{22c1}",         // xvee
    "\u{22c0}",         // xwedge
    "\u{fd}",           // yacute
    "\u{44f}",          // yacy
    "\u{177}",          // ycirc
    "\u{44b}",          // ycy
    "\u{a5}",           // yen
    "\u{1d536}",        // yfr
    "\u{457}",          // yicy
    "\u{1d56a}",        // yopf
    "\u{1d4ce}",        // yscr
    "\u{44e}",          // yucy
    "\u{ff}",           // yuml
    "\u{17a}",          // zacute
    "\u{17e}",          // zcaron
    "\u{437}",          // zcy
    "\u{17c}",          // zdot
    "\u{2128}",         // zeetrf
    "\u{3b6}",          // zeta
    "\u{1d537}",        // zfr
    "\u{436}",          // zhcy
    "\u{21dd}",         // zigrarr
    "\u{1d56b}",        // zopf
    "\u{1d4cf}",        // zscr
    "\u{200d}",         // zwj
    "\u{200c}",         // zwnj
);

/// Where each replacement text ends in `ENTITY_VALUES`.
pub(crate) static ENTITY_VALUE_ENDS: [u16; 2125] = [
    2, 3, 5, 7, 9, 11, 15, 17, 19, 21, 24, 26, 30, 33, 35, 39, 42, 44, 46, 49, 52, 55, 57, 60, 63,
    65, 69, 73, 75, 78, 81, 83, 85, 87, 90, 93, 96, 98, 100, 102, 105, 107, 109, 111, 114, 116,
    119, 122, 125, 128, 131, 134, 137, 140, 143, 146, 149, 152, 155, 158, 161, 164, 168, 171, 174,
    177, 180, 182, 184, 186, 189, 192, 195, 197, 199, 202, 204, 208, 210, 212, 214, 215, 217, 220,
    223, 227, 229, 232, 235, 238, 240, 243, 246, 249, 252, 255, 258, 261, 264, 267, 270, 273, 276,
    279, 282, 285, 287, 290, 293, 296, 299, 302, 305, 308, 311, 314, 317, 321, 323, 325, 327, 329,
    331, 333, 335, 337, 341, 343, 346, 348, 351, 354, 356, 360, 362, 365, 368, 371, 374, 377, 379,
    381, 384, 387, 389, 393, 396, 399, 403, 406, 409, 412, 414, 415, 417, 419, 421, 423, 425, 427,
    429, 433, 436, 440, 443, 446, 449, 452, 455, 458, 461, 465, 468, 470, 472, 473, 475, 478, 481,
    484, 487, 490, 492, 495, 498, 500, 502, 504, 506, 508, 510, 512, 515, 517, 520, 522, 525, 528,
    531, 534, 537, 540, 543, 545, 549, 551, 554, 556, 558, 560, 562, 564, 568, 572, 576, 578, 580,
    582, 584, 586, 588, 590, 594, 598, 602, 604, 605, 607, 609, 612, 615, 618, 620, 622, 624, 627,
    630, 633, 636, 639, 642, 645, 648, 651, 654, 657, 660, 663, 666, 669, 672, 675, 678, 681, 684,
    687, 690, 693, 696, 699, 702, 705, 708, 711, 714, 717, 720, 724, 727, 730, 732, 735, 738, 741,
    744, 747, 750, 754, 757, 760, 763, 766, 768, 771, 774, 776, 779, 782, 786, 789, 793, 796, 798,
    800, 802, 804, 806, 808, 811, 814, 817, 820, 823, 826, 827, 831, 834, 836, 839, 842, 845, 848,
    851, 854, 857, 862, 865, 868, 871, 876, 881, 884, 889, 892, 897, 902, 905, 910, 913, 916, 919,
    922, 927, 932, 935, 940, 945, 948, 953, 956, 959, 962, 967, 970, 975, 978, 983, 986, 992, 995,
    998, 1003, 1006, 1011, 1017, 1020, 1023, 1026, 1029, 1032, 1035, 1039, 1041, 1043, 1045, 1047,
    1049, 1051, 1053, 1057, 1059, 1061, 1063, 1065, 1069, 1072, 1075, 1078, 1082, 1084, 1086, 1089,
    1091, 1094, 1097, 1100, 1103, 1106, 1108, 1112, 1114, 1116, 1118, 1121, 1124, 1127, 1130, 1133,
    1136, 1139, 1142, 1145, 1148, 1151, 1155, 1157, 1158, 1162, 1165, 1169, 1172, 1174, 1176, 1179,
    1182, 1185, 1187, 1189, 1191, 1194, 1197, 1200, 1203, 1206, 1208, 1211, 1214, 1217, 1220, 1223,
    1226, 1229, 1232, 1235, 1238, 1241, 1244, 1247, 1250, 1253, 1256, 1259, 1262, 1265, 1268, 1271,
    1274, 1277, 1280, 1283, 1286, 1289, 1292, 1295, 1297, 1299, 1301, 1303, 1306, 1308, 1310, 1312,
    1314, 1318, 1321, 1324, 1327, 1330, 1332, 1335, 1339, 1342, 1345, 1348, 1351, 1354, 1357, 1360,
    1363, 1367, 1370, 1373, 1376, 1379, 1382, 1385, 1388, 1391, 1394, 1397, 1400, 1403, 1406, 1409,
    1411, 1414, 1416, 1418, 1419, 1421, 1423, 1425, 1427, 1431, 1434, 1436, 1442, 1445, 1448, 1451,
    1454, 1457, 1461, 1464, 1468, 1470, 1472, 1475, 1478, 1480, 1482, 1484, 1486, 1488, 1492, 1494,
    1496, 1497, 1500, 1503, 1506, 1509, 1512, 1514, 1518, 1521, 1524, 1527, 1530, 1533, 1536, 1539,
    1542, 1545, 1548, 1551, 1553, 1555, 1557, 1561, 1563, 1565, 1568, 1571, 1573, 1576, 1579, 1582,
    1585, 1588, 1591, 1592, 1595, 1598, 1601, 1605, 1609, 1613, 1616, 1618, 1621, 1625, 1629, 1633,
    1637, 1639, 1643, 1647, 1649, 1651, 1653, 1655, 1657, 1659, 1663, 1667, 1671, 1673, 1675, 1677,
    1679, 1681, 1683, 1686, 1688, 1691, 1694, 1698, 1700, 1702, 1705, 1710, 1713, 1715, 1717, 1719,
    1721, 1724, 1728, 1730, 1733, 1736, 1738, 1740, 1743, 1744, 1747, 1750, 1753, 1756, 1759, 1762,
    1765, 1768, 1771, 1774, 1777, 1780, 1783, 1786, 1789, 1792, 1795, 1798, 1801, 1804, 1807, 1809,
    1812, 1814, 1818, 1821, 1824, 1827, 1830, 1833, 1834, 1837, 1840, 1842, 1846, 1847, 1850, 1853,
    1855, 1857, 1860, 1863, 1866, 1869, 1871, 1874, 1877, 1880, 1883, 1886, 1889, 1892, 1895, 1898,
    1900, 1903, 1906, 1909, 1912, 1914, 1917, 1919, 1922, 1925, 1929, 1932, 1935, 1938, 1941, 1944,
    1947, 1950, 1953, 1956, 1959, 1962, 1965, 1968, 1971, 1974, 1977, 1980, 1983, 1986, 1989, 1992,
    1995, 1998, 2001, 2004, 2008, 2014, 2017, 2021, 2024, 2027, 2030, 2033, 2036, 2039, 2042, 2045,
    2048, 2051, 2054, 2057, 2060, 2063, 2066, 2069, 2072, 2075, 2078, 2081, 2084, 2087, 2090, 2093,
    2096, 2099, 2102, 2105, 2108, 2111, 2114, 2117, 2120, 2123, 2126, 2129, 2132, 2135, 2138, 2141,
    2144, 2147, 2150, 2153, 2156, 2159, 2162, 2165, 2167, 2169, 2173, 2176, 2179, 2182, 2183, 2186,
    2189, 2192, 2195, 2198, 2201, 2204, 2207, 2209, 2212, 2215, 2218, 2221, 2224, 2227, 2233, 2236,
    2238, 2241, 2243, 2245, 2247, 2250, 2253, 2255, 2257, 2260, 2262, 2264, 2268, 2270, 2273, 2276,
    2278, 2281, 2284, 2286, 2289, 2292, 2295, 2297, 2300, 2303, 2306, 2309, 2312, 2315, 2318, 2321,
    2324, 2327, 2328, 2331, 2334, 2335, 2336, 2339, 2342, 2345, 2348, 2351, 2354, 2357, 2361, 2364,
    2366, 2369, 2372, 2375, 2379, 2382, 2385, 2388, 2391, 2394, 2397, 2400, 2403, 2406, 2409, 2412,
    2415, 2418, 2421, 2424, 2427, 2430, 2436, 2439, 2442, 2445, 2448, 2451, 2454, 2456, 2459, 2462,
    2465, 2468, 2471, 2474, 2477, 2480, 2483, 2486, 2489, 2492, 2495, 2498, 2501, 2503, 2505, 2507,
    2510, 2513, 2516, 2519, 2521, 2523, 2526, 2529, 2533, 2536, 2539, 2542, 2545, 2548, 2551, 2553,
    2555, 2558, 2560, 2562, 2565, 2568, 2570, 2573, 2576, 2577, 2581, 2583, 2586, 2589, 2592, 2595,
    2598, 2601, 2604, 2607, 2610, 2613, 2616, 2619, 2622, 2626, 2628, 2631, 2633, 2636, 2639, 2642,
    2645, 2648, 2651, 2653, 2656, 2659, 2662, 2664, 2667, 2669, 2672, 2674, 2677, 2679, 2681, 2684,
    2687, 2691, 2694, 2696, 2699, 2702, 2705, 2708, 2711, 2714, 2717, 2719, 2722, 2725, 2728, 2731,
    2734, 2737, 2739, 2742, 2744, 2748, 2751, 2754, 2757, 2759, 2761, 2763, 2766, 2769, 2772, 2775,
    2778, 2779, 2782, 2785, 2788, 2791, 2794, 2797, 2800, 2803, 2806, 2808, 2810, 2812, 2815, 2816,
    2819, 2822, 2825, 2828, 2830, 2833, 2836, 2839, 2842, 2846, 2849, 2851, 2854, 2857, 2860, 2862,
    2866, 2869, 2872, 2875, 2878, 2880, 2883, 2885, 2888, 2891, 2894, 2897, 2900, 2902, 2905, 2908,
    2911, 2914, 2917, 2920, 2923, 2926, 2930, 2933, 2936, 2938, 2940, 2942, 2945, 2947, 2949, 2951,
    2953, 2956, 2959, 2962, 2965, 2968, 2971, 2974, 2977, 2980, 2983, 2989, 2992, 2996, 2999, 3002,
    3005, 3007, 3010, 3013, 3016, 3019, 3022, 3025, 3028, 3031, 3034, 3037, 3040, 3044, 3045, 3048,
    3051, 3054, 3057, 3058, 3061, 3064, 3067, 3070, 3073, 3076, 3079, 3082, 3085, 3088, 3091, 3094,
    3100, 3106, 3109, 3112, 3114, 3117, 3119, 3122, 3125, 3128, 3131, 3133, 3136, 3139, 3142, 3145,
    3149, 3152, 3155, 3158, 3161, 3164, 3167, 3171, 3174, 3178, 3181, 3183, 3186, 3189, 3191, 3194,
    3196, 3198, 3200, 3202, 3205, 3209, 3211, 3214, 3217, 3220, 3223, 3226, 3228, 3230, 3233, 3236,
    3239, 3241, 3244, 3246, 3249, 3252, 3255, 3258, 3260, 3263, 3266, 3269, 3272, 3275, 3278, 3280,
    3282, 3286, 3288, 3291, 3293, 3297, 3300, 3303, 3306, 3309, 3312, 3315, 3318, 3320, 3322, 3324,
    3326, 3328, 3332, 3334, 3338, 3342, 3344, 3346, 3348, 3350, 3352, 3354, 3358, 3360, 3362, 3364,
    3368, 3372, 3375, 3378, 3381, 3384, 3387, 3390, 3393, 3395, 3398, 3401, 3403, 3406, 3409, 3412,
    3415, 3417, 3420, 3423, 3426, 3429, 3432, 3435, 3438, 3441, 3444, 3447, 3450, 3453, 3459, 3462,
    3465, 3466, 3467, 3470, 3473, 3476, 3478, 3480, 3483, 3484, 3486, 3489, 3492, 3495, 3498, 3501,
    3504, 3507, 3510, 3513, 3516, 3519, 3522, 3525, 3528, 3531, 3534, 3537, 3540, 3543, 3546, 3549,
    3552, 3555, 3558, 3561, 3564, 3570, 3573, 3576, 3579, 3582, 3585, 3588, 3591, 3594, 3597, 3601,
    3604, 3607, 3610, 3613, 3616, 3619, 3621, 3624, 3627, 3630, 3633, 3636, 3638, 3641, 3644, 3647,
    3650, 3653, 3656, 3659, 3662, 3665, 3668, 3671, 3674, 3677, 3680, 3683, 3686, 3689, 3692, 3695,
    3699, 3702, 3705, 3708, 3709, 3712, 3715, 3718, 3719, 3722, 3725, 3728, 3731, 3734, 3737, 3740,
    3743, 3747, 3750, 3753, 3756, 3759, 3760, 3763, 3766, 3768, 3769, 3772, 3775, 3778, 3781, 3784,
    3787, 3790, 3793, 3796, 3799, 3802, 3805, 3808, 3814, 3820, 3823, 3825, 3828, 3831, 3834, 3837,
    3840, 3843, 3846, 3849, 3852, 3855, 3857, 3860, 3863, 3867, 3870, 3872, 3875, 3876, 3879, 3881,
    3884, 3887, 3890, 3893, 3896, 3899, 3902, 3905, 3909, 3912, 3916, 3919, 3921, 3924, 3927, 3932,
    3938, 3943, 3946, 3949, 3954, 3960, 3965, 3968, 3971, 3974, 3977, 3979, 3985, 3988, 3993, 3998,
    4000, 4003, 4006, 4009, 4012, 4014, 4019, 4024, 4027, 4029, 4031, 4034, 4039, 4042, 4044, 4047,
    4050, 4053, 4056, 4059, 4062, 4067, 4070, 4073, 4078, 4081, 4084, 4088, 4093, 4096, 4099, 4104,
    4109, 4114, 4117, 4120, 4123, 4126, 4129, 4132, 4135, 4138, 4141, 4144, 4146, 4149, 4154, 4157,
    4160, 4163, 4166, 4169, 4172, 4177, 4182, 4187, 4190, 4193, 4196, 4199, 4202, 4205, 4209, 4211,
    4214, 4219, 4224, 4227, 4230, 4233, 4236, 4239, 4242, 4245, 4248, 4251, 4257, 4262, 4265, 4268,
    4271, 4276, 4279, 4284, 4287, 4290, 4295, 4300, 4303, 4306, 4309, 4312, 4315, 4320, 4324, 4327,
    4330, 4333, 4336, 4339, 4342, 4345, 4348, 4351, 4354, 4359, 4362, 4368, 4371, 4376, 4379, 4384,
    4387, 4392, 4395, 4401, 4404, 4409, 4412, 4414, 4417, 4420, 4423, 4426, 4429, 4431, 4432, 4435,
    4438, 4441, 4444, 4450, 4453, 4459, 4463, 4466, 4469, 4475, 4479, 4485, 4488, 4494, 4500, 4503,
    4506, 4509, 4512, 4515, 4518, 4520, 4523, 4526, 4528, 4530, 4533, 4535, 4538, 4541, 4544, 4546,
    4549, 4553, 4555, 4557, 4560, 4563, 4565, 4568, 4571, 4574, 4577, 4580, 4583, 4585, 4587, 4589,
    4592, 4595, 4599, 4602, 4605, 4608, 4611, 4614, 4617, 4620, 4623, 4625, 4627, 4630, 4633, 4636,
    4639, 4642, 4644, 4647, 4649, 4652, 4655, 4657, 4660, 4663, 4665, 4668, 4671, 4674, 4677, 4679,
    4680, 4681, 4684, 4687, 4690, 4694, 4696, 4698, 4701, 4704, 4706, 4709, 4711, 4714, 4717, 4720,
    4721, 4724, 4727, 4730, 4733, 4736, 4739, 4741, 4744, 4747, 4749, 4752, 4756, 4758, 4761, 4764,
    4767, 4770, 4773, 4776, 4779, 4782, 4785, 4788, 4791, 4794, 4797, 4800, 4803, 4806, 4809, 4812,
    4815, 4818, 4821, 4824, 4827, 4830, 4833, 4836, 4840, 4842, 4845, 4849, 4852, 4856, 4859, 4863,
    4866, 4869, 4870, 4873, 4874, 4877, 4880, 4883, 4886, 4889, 4894, 4896, 4899, 4902, 4905, 4908,
    4911, 4914, 4916, 4919, 4922, 4925, 4928, 4931, 4934, 4937, 4940, 4943, 4946, 4949, 4952, 4955,
    4958, 4961, 4964, 4967, 4968, 4969, 4972, 4975, 4978, 4980, 4982, 4985, 4986, 4988, 4991, 4994,
    4997, 5000, 5003, 5006, 5009, 5012, 5015, 5018, 5020, 5023, 5026, 5030, 5033, 5036, 5039, 5041,
    5043, 5046, 5049, 5052, 5055, 5058, 5061, 5064, 5067, 5070, 5072, 5075, 5078, 5081, 5084, 5087,
    5090, 5093, 5096, 5099, 5102, 5105, 5109, 5112, 5115, 5116, 5119, 5122, 5125, 5128, 5132, 5135,
    5136, 5139, 5142, 5145, 5148, 5151, 5154, 5157, 5160, 5163, 5166, 5168, 5171, 5174, 5177, 5180,
    5182, 5185, 5188, 5190, 5192, 5195, 5198, 5201, 5204, 5207, 5209, 5212, 5215, 5218, 5221, 5224,
    5227, 5230, 5232, 5233, 5236, 5239, 5242, 5245, 5249, 5252, 5255, 5257, 5259, 5262, 5265, 5267,
    5269, 5271, 5273, 5276, 5279, 5282, 5285, 5288, 5291, 5294, 5297, 5300, 5303, 5306, 5309, 5312,
    5315, 5318, 5321, 5324, 5327, 5330, 5336, 5338, 5339, 5342, 5345, 5349, 5352, 5355, 5358, 5361,
    5367, 5370, 5376, 5379, 5382, 5385, 5388, 5391, 5394, 5397, 5400, 5403, 5406, 5409, 5412, 5415,
    5419, 5422, 5425, 5428, 5431, 5434, 5436, 5438, 5440, 5443, 5446, 5449, 5452, 5455, 5458, 5461,
    5464, 5467, 5470, 5473, 5476, 5479, 5482, 5485, 5488, 5491, 5494, 5497, 5500, 5503, 5506, 5509,
    5512, 5515, 5518, 5521, 5524, 5527, 5529, 5531, 5533, 5536, 5539, 5542, 5545, 5548, 5551, 5554,
    5557, 5560, 5563, 5566, 5569, 5572, 5575, 5578, 5581, 5584, 5587, 5590, 5593, 5596, 5599, 5602,
    5605, 5608, 5610, 5613, 5615, 5618, 5620, 5622, 5624, 5627, 5630, 5634, 5637, 5640, 5642, 5644,
    5646, 5649, 5652, 5655, 5658, 5661, 5663, 5665, 5667, 5670, 5673, 5676, 5679, 5682, 5685, 5688,
    5691, 5695, 5698, 5701, 5704, 5707, 5710, 5713, 5716, 5719, 5722, 5725, 5728, 5731, 5734, 5737,
    5740, 5743, 5746, 5749, 5753, 5755, 5757, 5759, 5762, 5765, 5768, 5771, 5774, 5776, 5779, 5781,
    5783, 5785, 5787, 5790, 5792, 5795, 5798, 5802, 5804, 5807, 5810, 5813, 5816, 5819, 5822, 5825,
    5827, 5829, 5831, 5835, 5838, 5841, 5844, 5847, 5850, 5852, 5854, 5856, 5859, 5862, 5865, 5868,
    5870, 5873, 5877, 5880, 5882, 5885, 5888, 5891, 5893, 5896, 5899, 5902, 5905, 5908, 5911, 5913,
    5915, 5918, 5920, 5922, 5925, 5928, 5930, 5932, 5938, 5944, 5950, 5956, 5958, 5961, 5964, 5966,
    5969, 5972, 5975, 5978, 5981, 5982, 5983, 5987, 5990, 5996, 6002, 6006, 6009, 6012, 6016, 6022,
    6028, 6034, 6040, 6043, 6045, 6048, 6051, 6054, 6057, 6061, 6065, 6068, 6071, 6074, 6078, 6081,
    6084, 6087, 6090, 6094, 6097, 6100, 6102, 6105, 6108, 6111, 6114, 6117, 6121, 6124, 6127, 6130,
    6133, 6137, 6140, 6143, 6146, 6149, 6152, 6154, 6156, 6158, 6160, 6162, 6166, 6168, 6172, 6176,
    6178, 6180, 6182, 6184, 6186, 6188, 6191, 6193, 6197, 6199, 6202, 6206, 6210, 6213, 6216,
];
