//! Hidden search words for the built-in apps: products people already know, file formats and
//! generic terms in the languages AnyCenter speaks. They are never shown; they only make
//! "Corel" find AnyVector and "Snagit" find AnyCapture. The remote `catalog.json` can extend
//! them per app with its own `keywords`.

/// Vector illustration, page layout, sign-making and cutting software, file formats and words.
pub const ANYVECTOR: &[&str] = &[
    // Corel family
    "CorelDRAW", "Corel DRAW", "CorelDRAW Graphics Suite", "CorelDRAW Standard", "CorelDRAW Essentials",
    "CorelDRAW Home & Student", "CorelDRAW Technical Suite", "Corel Designer", "Corel Vector", "Corel",
    "Corel Xara", "CorelTRACE", "Corel PowerTRACE", "CorelLASER", "Corel Photo-Paint",
    // Adobe
    "Adobe Illustrator", "Illustrator", "Illustrator Draw", "Adobe InDesign", "InDesign", "Adobe FreeHand",
    "Macromedia FreeHand", "FreeHand", "Adobe PageMaker", "PageMaker", "Adobe Express", "Adobe Fresco",
    // Serif / Affinity
    "Affinity Designer", "Affinity Publisher", "Affinity", "Serif DrawPlus", "DrawPlus", "Serif PagePlus",
    "PagePlus",
    // Other vector editors
    "Inkscape", "Sketch", "Figma", "Penpot", "Lunacy", "Gravit Designer", "Gravit", "Vectornator",
    "Linearity Curve", "Linearity", "Xara Designer Pro", "Xara Photo & Graphic Designer", "Xara Xtreme",
    "Xara Cloud", "Xara", "Boxy SVG", "Vectr", "Method Draw", "SVG-Edit", "Janvas", "Amadine",
    "Autodesk Graphic", "iDraw", "Concepts", "Vectorpea", "Vecteezy Editor", "Canva", "Microsoft Visio",
    "Visio", "SmartDraw", "LibreOffice Draw", "OpenOffice Draw", "Karbon", "Calligra Karbon", "sK1",
    "Skencil", "Sodipodi", "Expression Design", "Microsoft Expression Design", "DesignEvo", "Logo Maker",
    "Vector Magic", "Vectorizer", "Potrace", "Mischief", "Krita",
    // Layout and desktop publishing
    "Scribus", "QuarkXPress", "Quark", "Microsoft Publisher", "Publisher", "VivaDesigner", "Swift Publisher",
    "Lucidpress", "Marq",
    // Sign making, plotters, vinyl and laser cutting
    "SignLab", "FlexiSIGN", "Flexi", "SignMaster", "CutStudio", "Silhouette Studio", "Cricut Design Space",
    "Easy Cut Studio", "Sure Cuts A Lot", "Make The Cut", "LightBurn", "VinylMaster", "Inkcut",
    "Graphtec Studio", "ScanNCut", "CanvasWorkspace",
    // File formats
    "cdr", "cmx", "cdt", "ai", "eps", "svg", "svgz", "pdf", "wmf", "emf", "dxf", "plt", "hpgl", "afdesign",
    // Generic words
    "vector", "vector graphics", "vector editor", "vector illustration", "svg editor", "illustration",
    "drawing", "draw", "logo", "logo design", "graphic design", "bezier", "pen tool", "node editing",
    "page layout", "layout", "desktop publishing", "dtp", "prepress", "sign making", "plotter",
    "vinyl cutting", "laser cutting", "clipart", "artwork", "poster", "flyer", "brochure", "business card",
    "vetor", "vetorial", "vetores", "ilustração", "desenho", "desenhar", "design gráfico", "diagramação",
    "editoração", "plotagem", "recorte de vinil", "corte a laser", "logotipo", "cartão de visita",
    "vectorial", "vectores", "ilustración", "dibujo", "dibujar", "diseño gráfico", "maquetación",
    "rotulación", "corte de vinilo", "tarjeta de presentación",
    "Vektorgrafik", "Zeichenprogramm", "Grafikdesign", "vectoriel", "dessin", "illustrazione",
    "grafica vettoriale", "grafika wektorowa", "vektorová grafika", "векторная графика", "vektör",
    "矢量图", "向量圖", "ベクター",
];

/// Font managers, font viewers, font services and editors, file formats and words.
pub const ANYFONT: &[&str] = &[
    "NexusFont", "Nexus Font", "FontBase", "Suitcase Fusion", "Suitcase", "Extensis", "Extensis Connect",
    "Universal Type Server", "FontExpert", "Font Expert", "Typeface", "RightFont", "Font Book", "FontAgent",
    "FontAgent Pro", "Insider Software", "MainType", "High-Logic MainType", "High-Logic", "AMP Font Viewer",
    "Fontcase", "Adobe Fonts", "Typekit", "Google Fonts", "Fonts Ninja", "FontSuit", "Font Manager",
    "Font Viewer", "X-Fonter", "The Font Thing", "Bitstream Font Navigator", "Font Navigator",
    "Adobe Type Manager", "Corel Font Manager", "FontMassive", "Typograf", "Monotype SkyFonts", "SkyFonts",
    "Monotype Fonts", "FontDrop", "Wordmark", "Fontjoy", "FontStand", "Fontshop", "MyFonts",
    "Font Squirrel", "DaFont", "1001 Fonts", "FontSpace", "Fontesk", "FontGet", "FontExplorer X",
    "FontExplorer X Pro", "Linotype FontExplorer", "Fontmatrix", "Font Runner", "Opcion", "Fonty",
    "WhatTheFont", "FontForge", "FontLab", "Glyphs", "FontCreator", "BirdFont", "Windows Fonts",
    "Fonts folder", "Character Map",
    // File formats
    "ttf", "otf", "ttc", "otc", "woff", "woff2", "pfb", "pfm", "TrueType", "OpenType", "PostScript Type 1",
    "variable fonts",
    // Generic words
    "font", "fonts", "typeface", "typography", "glyph", "install fonts", "uninstall fonts", "activate fonts",
    "font collection", "font preview", "compare fonts", "font organizer",
    "fonte", "fontes", "tipografia", "tipo de letra", "instalar fontes", "gerenciador de fontes",
    "fuente", "fuentes", "tipografía", "gestor de fuentes", "instalar fuentes",
    "Schriftart", "Schriften", "police", "polices", "carattere", "caratteri", "lettertype", "czcionka",
    "písmo", "teckensnitt", "шрифт", "yazı tipi", "字体", "字型", "フォント",
];

/// Screenshot, screen recording and annotation tools, and words.
pub const ANYCAPTURE: &[&str] = &[
    "Snagit", "TechSmith", "TechSmith Capture", "Jing", "Camtasia", "Greenshot", "ShareX", "Lightshot",
    "Snipping Tool", "Snip & Sketch", "Snip and Sketch", "Screen Sketch", "PicPick", "Gyazo", "Monosnap",
    "CleanShot", "CleanShot X", "Skitch", "FastStone Capture", "FastStone", "Screenpresso", "Flameshot",
    "Ashampoo Snap", "ScreenRec", "Bandicam", "OBS", "OBS Studio", "Streamlabs", "Loom",
    "Screencast-O-Matic", "ScreenPal", "Movavi Screen Recorder", "Movavi", "Apowersoft", "ApowerREC",
    "Icecream Screen Recorder", "Fraps", "Xbox Game Bar", "Game Bar", "NVIDIA ShadowPlay", "ShadowPlay",
    "GeForce Experience", "NVIDIA App", "AMD ReLive", "Debut Video Capture", "Ezvid", "CamStudio",
    "Free Cam", "FlashBack Express", "BB FlashBack", "D3DGear", "Mirillis Action", "Dxtory",
    "Nimbus Capture", "Awesome Screenshot", "FireShot", "Droplr", "Zappy", "CloudApp", "Zight",
    "Markup Hero", "Shottr", "Kap", "Xnapper", "Screenshot Captor", "WinSnap", "HyperSnap", "ScreenHunter",
    "Gadwin PrintScreen", "Snappy", "TinyTake", "Recordit", "Peek", "Kazam", "SimpleScreenRecorder",
    "vokoscreen", "Spectacle", "ksnip", "Shutter", "Capto", "ScreenFlow", "Snapnab", "ScreenToGif",
    "LICEcap", "Gifox", "GIPHY Capture", "Clipchamp", "Vidyard", "Veed", "Tella", "DemoCreator",
    "Wondershare DemoCreator", "EaseUS RecExperts", "Aiseesoft Screen Recorder", "iTop Screen Recorder",
    "Screenity", "PrtScn", "PrtSc", "Print Screen", "PrintScreen", "Win Shift S",
    // Generic words
    "screenshot", "screen shot", "screen capture", "screengrab", "screen grab", "capture", "snip",
    "snipping", "screen recorder", "screen recording", "record screen", "screencast", "video capture",
    "gif recorder", "annotate", "annotation", "scrolling capture",
    "captura de tela", "capturar tela", "print de tela", "printar", "ferramenta de captura",
    "gravador de tela", "gravar tela", "gravação de tela", "anotar",
    "captura de pantalla", "capturar pantalla", "recortes", "grabador de pantalla", "grabar pantalla",
    "grabación de pantalla", "Bildschirmfoto", "Bildschirmaufnahme", "capture d'écran",
    "enregistreur d'écran", "cattura schermo", "registrazione schermo", "zrzut ekranu", "snímek obrazovky",
    "skärmdump", "schermafbeelding", "скриншот", "ekran görüntüsü", "截图", "截圖", "スクリーンショット",
];
