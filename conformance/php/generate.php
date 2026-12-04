<?php

// Generates deterministic PHP parity fixtures for laravolt/avatar 8.0.2.
// Run via `conformance/generate.sh` (or `scripts/kit parity regenerate`).

declare(strict_types=1);

require __DIR__ . '/vendor/autoload.php';

use Illuminate\Cache\ArrayStore;
use Illuminate\Cache\Repository as CacheRepository;
use Illuminate\Container\Container;
use Illuminate\Filesystem\FilesystemAdapter;
use Illuminate\Support\Carbon;
use Illuminate\Support\Str;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Facade as IlluminateFacade;
use Illuminate\Support\Facades\Storage;
use Laravolt\Avatar\Avatar;
use Laravolt\Avatar\Concerns\ImageExport;
use Laravolt\Avatar\Concerns\StorageOptimization;
use Laravolt\Avatar\Facade as AvatarFacade;
use Laravolt\Avatar\Generator\DefaultGenerator;
use Laravolt\Avatar\Generator\GeneratorInterface;
use Laravolt\Avatar\HDAvatar;
use Laravolt\Avatar\HDAvatarResponse;
use Laravolt\Avatar\LumenServiceProvider;
use Laravolt\Avatar\ServiceProvider;
use League\Flysystem\Filesystem;
use League\Flysystem\Local\LocalFilesystemAdapter;

const FORMAT_VERSION = 1;
const FROZEN_ISO = '2026-12-04T00:00:00Z';

Carbon::setTestNow(Carbon::parse(FROZEN_ISO, 'UTC'));

$vendorAvatar = __DIR__ . '/vendor/laravolt/avatar';
$openSansPath = realpath($vendorAvatar . '/fonts/OpenSans-Bold.ttf');
$rockwellPath = realpath($vendorAvatar . '/fonts/rockwell.ttf');
if ($openSansPath === false || $rockwellPath === false) {
    throw new RuntimeException('Bundled upstream fonts missing in vendor/laravolt/avatar/fonts');
}

$casesDir = dirname(__DIR__) . '/cases';
$outDir = dirname(__DIR__) . '/fixtures';
$rasterRefDir = $outDir . '/raster_ref';

// Clean existing generated outputs (except .gitkeep if any)
if (is_dir($outDir)) {
    foreach (glob($outDir . '/*.json') ?: [] as $f) {
        unlink($f);
    }
    if (is_dir($rasterRefDir)) {
        foreach (glob($rasterRefDir . '/*') ?: [] as $f) {
            if (is_file($f)) {
                unlink($f);
            }
        }
    }
}
@mkdir($outDir, 0o755, true);
@mkdir($rasterRefDir, 0o755, true);

// Collect pinned package versions
$installed = json_decode((string) file_get_contents(__DIR__ . '/vendor/composer/installed.json'), true, flags: JSON_THROW_ON_ERROR);
$tracked = [
    'intervention/gif',
    'intervention/image',
    'laravel/framework',
    'laravolt/avatar',
    'voku/portable-ascii',
];
$packages = [];
foreach ($installed['packages'] ?? $installed as $pkg) {
    if (in_array($pkg['name'], $tracked, true)) {
        $packages[$pkg['name']] = $pkg['version'];
    }
}
ksort($packages);

$provenance = [
    'generator' => 'conformance/php/generate.php',
    'php' => PHP_MAJOR_VERSION . '.' . PHP_MINOR_VERSION,
    'precision' => (int) ini_get('precision'),
    'locale' => 'C.UTF-8',
    'timezone' => date_default_timezone_get(),
    'packages' => $packages,
];

function ok(mixed $value, ?array $sideEffects = null): array
{
    $out = ['status' => 'ok', 'value' => $value];
    if ($sideEffects !== null) {
        $out['side_effects'] = $sideEffects;
    }

    return $out;
}

function err(Throwable $e, ?array $sideEffects = null): array
{
    $out = [
        'status' => 'error',
        'class' => $e::class,
        'message' => $e->getMessage(),
    ];
    if ($sideEffects !== null) {
        $out['side_effects'] = $sideEffects;
    }

    return $out;
}
/**
 * A deterministic sample of strings for the ASCII transliteration sweep: Latin-1 Supplement and
 * Latin Extended-A, strided samples of every other plane, every multi-character key of the
 * `voku/portable-ascii` table (alone and between letters), and a few control and whitespace oddities.
 *
 * @return list<string>
 */
function unicode_sample(): array
{
    $out = [];
    for ($cp = 0xA0; $cp <= 0x17F; $out[] = mb_chr($cp, 'UTF-8'), $cp++);
    foreach ([[0x180, 0x2FFF, 11], [0x3000, 0xFFFF, 29], [0x10000, 0x10FFFF, 997]] as [$from, $to, $step]) {
        for ($cp = $from; $cp <= $to; $cp += $step) {
            if ($cp >= 0xD800 && $cp <= 0xDFFF) {
                continue;
            }
            $out[] = mb_chr($cp, 'UTF-8');
        }
    }
    $map = (new ReflectionMethod(\voku\helper\ASCII::class, 'getAsciiAllReplacementMap'))
        ->invoke(null, false, false);
    foreach (array_keys($map) as $key) {
        if (mb_strlen($key, 'UTF-8') > 1) {
            $out[] = $key;
            $out[] = 'a' . $key . 'b';
        }
    }

    return array_values(array_unique(array_merge($out, [
        "\t", "\n", "\r\n", "\x0B", "\x00", "\x7F", "\x10", "\x13", "\x1B", "e\u{0301}", "\u{0301}",
        "a\u{00A0}b", "a\u{200B}b", "a\u{200D}b", "a\u{3000}b", "a\u{FEFF}b", "\u{FFFD}", "ß", "ẞ",
    ])));
}

function makeTempDir(string $prefix): string
{
    $dir = sys_get_temp_dir() . '/' . $prefix . '_' . bin2hex(random_bytes(6));
    mkdir($dir, 0o755, true);

    return $dir;
}

function removeDir(string $dir): void
{
    if (! is_dir($dir)) {
        return;
    }
    $it = new RecursiveIteratorIterator(
        new RecursiveDirectoryIterator($dir, FilesystemIterator::SKIP_DOTS),
        RecursiveIteratorIterator::CHILD_FIRST
    );
    foreach ($it as $item) {
        if ($item->isDir()) {
            rmdir($item->getPathname());
        } else {
            unlink($item->getPathname());
        }
    }
    rmdir($dir);
}

/**
 * Normalize dynamic file paths in Avatar snapshots.
 */
function snapshotAvatar(Avatar $avatar): array
{
    $font = $avatar->getAttribute('font');
    $fonts = $avatar->getAttribute('fonts');

    return [
        'name' => $avatar->getAttribute('name'),
        'initials' => $avatar->getInitial(),
        'shape' => $avatar->getShape(),
        'chars' => $avatar->getAttribute('chars'),
        'width' => $avatar->getAttribute('width'),
        'height' => $avatar->getAttribute('height'),
        'responsive' => $avatar->getAttribute('responsive'),
        'fontSize' => $avatar->getAttribute('fontSize'),
        'fontFamily' => $avatar->getAttribute('fontFamily'),
        'background' => $avatar->getBackground(),
        'foreground' => $avatar->getForeground(),
        'borderSize' => $avatar->getAttribute('borderSize'),
        'borderColor' => $avatar->getAttribute('borderColor'),
        'borderRadius' => $avatar->getAttribute('borderRadius'),
        'ascii' => $avatar->getAttribute('ascii'),
        'uppercase' => $avatar->getAttribute('uppercase'),
        'rtl' => $avatar->getAttribute('rtl'),
        'font_basename' => is_string($font) ? basename($font) : null,
        'fonts_basenames' => array_map(static fn ($f) => is_string($f) ? basename($f) : $f, is_array($fonts) ? $fonts : []),
    ];
}

function loadLaravelConfig(string $vendorAvatar): array
{
    return require $vendorAvatar . '/config/config.php';
}

function normalizeConfigPaths(array $cfg): array
{
    if (isset($cfg['fonts']) && is_array($cfg['fonts'])) {
        $cfg['fonts'] = array_map(static fn ($f) => is_string($f) ? basename($f) : $f, $cfg['fonts']);
    }

    return $cfg;
}

/**
 * Rasteriser-independent probes for a generated avatar image.
 *
 * `fill` and `border` sit in solid areas away from the glyph, so they only change when PHP's
 * shape, colour or transparency behaviour changes. `glyph_bounds` and `glyph_ink_pixels` depend
 * on the pinned image's font rasteriser; ports compare them with a tolerance.
 *
 * @param int $borderSize the avatar's border size in pixels (0 = none)
 */
function inspectImageBytes(string $bytes, int $borderSize = 0): array
{
    $info = getimagesizefromstring($bytes);
    if ($info === false) {
        throw new RuntimeException('Failed to decode generated image bytes');
    }
    $gd = imagecreatefromstring($bytes);
    if ($gd === false) {
        throw new RuntimeException('GD failed to load image bytes');
    }
    $w = imagesx($gd);
    $h = imagesy($gd);
    $cx = intdiv($w, 2);
    $cy = intdiv($h, 2);

    $pixelAt = static function ($gd, int $x, int $y): array {
        $idx = imagecolorat($gd, $x, $y);
        $rgba = imagecolorsforindex($gd, $idx);
        // GD alpha is 0 (opaque) .. 127 (transparent); convert to standard 0..255 alpha
        $alpha255 = (int) round((127 - $rgba['alpha']) * 255 / 127);

        return [$rgba['red'], $rgba['green'], $rgba['blue'], $alpha255];
    };

    $clampY = static fn (int $y): int => min(max($y, 0), $h - 1);
    $samples = [
        'corner' => $pixelAt($gd, 0, 0),
        'corner_opposite' => $pixelAt($gd, $w - 1, $h - 1),
        'center' => $pixelAt($gd, $cx, $cy),
        // top-centre, inside the stroke band of a bordered circle or square
        'border' => $borderSize > 0 ? $pixelAt($gd, $cx, $clampY(intdiv($borderSize, 2))) : null,
        // top-centre below the stroke band and above the glyph: solid fill
        'fill' => $pixelAt($gd, $cx, $clampY($borderSize + 2)),
        'fill_left' => $pixelAt($gd, intdiv($w, 4), $clampY($borderSize + 2)),
    ];
    if ($samples['border'] === null) {
        unset($samples['border']);
    }

    // Glyph ink: opaque pixels in the middle band whose colour is far from the fill colour and,
    // when the avatar has a border, from the border colour too (so a ring is never counted as ink).
    $bg = $samples['fill'];
    $border = $samples['border'] ?? null;
    $minX = $w;
    $minY = $h;
    $maxX = -1;
    $maxY = -1;
    $inkPixels = 0;
    $x0 = (int) floor($w * 0.12);
    $x1 = (int) ceil($w * 0.88);
    $y0 = (int) floor($h * 0.12);
    $y1 = (int) ceil($h * 0.88);
    $far = static fn (array $a, array $b): bool => abs($a[0] - $b[0]) + abs($a[1] - $b[1]) + abs($a[2] - $b[2]) > 60;
    for ($y = $y0; $y < $y1; $y++) {
        for ($x = $x0; $x < $x1; $x++) {
            $p = $pixelAt($gd, $x, $y);
            if ($p[3] < 128 || !$far($p, $bg) || ($border !== null && !$far($p, $border))) {
                continue;
            }
            $inkPixels++;
            $minX = min($minX, $x);
            $minY = min($minY, $y);
            $maxX = max($maxX, $x);
            $maxY = max($maxY, $y);
        }
    }

    return [
        'mime' => $info['mime'],
        'width' => $w,
        'height' => $h,
        'samples' => $samples,
        'has_glyph_ink' => $inkPixels > 0,
        'glyph_ink_pixels' => $inkPixels,
        'glyph_bounds' => $inkPixels > 0 ? ['min_x' => $minX, 'min_y' => $minY, 'max_x' => $maxX, 'max_y' => $maxY] : null,
    ];
}

// Minimal local storage facade wiring for HD tests
class SimpleDiskManager
{
    /** @var array<string, FilesystemAdapter> */
    private array $disks = [];

    public function __construct(string $defaultRoot)
    {
        $this->addDisk('local', $defaultRoot);
    }

    public function addDisk(string $name, string $root): void
    {
        @mkdir($root, 0o755, true);
        $adapter = new LocalFilesystemAdapter($root);
        $fs = new Filesystem($adapter);
        $this->disks[$name] = new FilesystemAdapter($fs, $adapter, [
            'root' => $root,
            'url' => 'https://cdn.test/' . $name,
        ]);
    }

    public function disk(?string $name = null): FilesystemAdapter
    {
        $key = $name ?? 'local';
        if (! isset($this->disks[$key])) {
            throw new InvalidArgumentException("Unknown disk {$key}");
        }

        return $this->disks[$key];
    }

    public function __call(string $method, array $args): mixed
    {
        return $this->disk('local')->$method(...$args);
    }
}

class SpyCacheRepository extends CacheRepository
{
    /** @var array<int, array<string, mixed>> */
    public array $log = [];

    public function __construct()
    {
        parent::__construct(new ArrayStore());
    }

    public function get($key, $default = null): mixed
    {
        $val = parent::get($key, $default);
        $this->log[] = [
            'op' => 'get',
            'key' => $key,
            'hit' => $val !== null,
            'value_type' => get_debug_type($val),
        ];

        return $val;
    }

    public function put($key, $value, $ttl = null): bool
    {
        $this->log[] = [
            'op' => 'put',
            'key' => $key,
            'ttl' => $ttl,
            'value_type' => get_debug_type($value),
        ];

        return parent::put($key, $value, $ttl);
    }

    public function forever($key, $value): bool
    {
        $this->log[] = [
            'op' => 'forever',
            'key' => $key,
            'value_type' => get_debug_type($value),
        ];

        return parent::forever($key, $value);
    }
}

function runConfigCase(array $case, string $vendorAvatar): array
{
    $op = $case['input']['op'];
    if ($op === 'snapshot_base_config') {
        $cfg = normalizeConfigPaths(require $vendorAvatar . '/config/config.php');

        return ok($cfg);
    }
    if ($op === 'snapshot_hd_config') {
        $cfg = require $vendorAvatar . '/config/config-hd.php';
        // Normalize dynamic Expires header to a boolean shape check
        $expires = $cfg['api']['headers']['Expires'] ?? null;
        $cfg['api']['headers']['Expires'] = is_string($expires) && str_ends_with($expires, ' GMT') ? '<RFC7231_PLUS_1Y>' : $expires;

        return ok($cfg);
    }
    if ($op === 'compare_hd_config_files') {
        $a = require $vendorAvatar . '/config/config-hd.php';
        $b = require $vendorAvatar . '/config/hd-avatar.php';
        unset($a['api']['headers']['Expires'], $b['api']['headers']['Expires']);

        return ok(['identical_excluding_dynamic_expires' => ($a === $b)]);
    }
    if ($op === 'snapshot_laravel_provider') {
        $composer = json_decode((string) file_get_contents($vendorAvatar . '/composer.json'), true, flags: JSON_THROW_ON_ERROR);
        $sp = new class(new Container()) extends ServiceProvider {
            public function inspect(): array
            {
                return [
                    'provides' => $this->provides(),
                    'defer' => $this->defer,
                ];
            }
        };
        $facadeRef = new ReflectionMethod(AvatarFacade::class, 'getFacadeAccessor');

        return ok([
            'provider' => $sp->inspect(),
            'facade_accessor' => $facadeRef->invoke(null),
            'composer_laravel' => $composer['extra']['laravel'] ?? [],
            'config_merge_keys' => ['laravolt.avatar', 'laravolt.avatar.hd'],
            'publish_targets' => ['laravolt/avatar.php', 'laravolt/avatar-hd.php'],
        ]);
    }
    if ($op === 'snapshot_lumen_provider') {
        $sp = new class(new Container()) extends LumenServiceProvider {
            public function inspect(): array
            {
                return [
                    'provides' => $this->provides(),
                    'defer' => $this->defer,
                ];
            }
        };

        return ok([
            'provider' => $sp->inspect(),
            'config_merge_keys' => ['laravolt.avatar'],
            'publish_targets' => ['laravolt/avatar.php'],
        ]);
    }
    throw new InvalidArgumentException("Unknown config op: {$op}");
}

function runInitialsCase(array $case): array
{
    $in = $case['input'];
    if (($in['op'] ?? null) === 'email_sweep') {
        $gen = new DefaultGenerator();
        $out = [];
        foreach ($in['inputs'] as $s) {
            $out[$s] = $gen->make($s, 2, false, false, false);
        }

        return ok($out);
    }
    if (($in['op'] ?? null) === 'ascii_sweep') {
        $out = [];
        foreach (unicode_sample() as $s) {
            $out[$s] = Str::ascii($s);
        }

        return ok($out);
    }
    if (($in['op'] ?? null) === 'custom_generator') {
        $captured = null;
        $gen = new class($captured) implements GeneratorInterface {
            public function __construct(public mixed &$captured) {}

            public function make(?string $name, int $length, bool $uppercase, bool $ascii, bool $rtl): string
            {
                $this->captured = compact('name', 'length', 'uppercase', 'ascii', 'rtl');

                return 'CUST';
            }
        };
        $avatar = new Avatar([
            'chars' => $in['length'],
            'uppercase' => $in['uppercase'],
            'ascii' => $in['ascii'],
            'rtl' => $in['rtl'],
        ]);
        $avatar->setGenerator($gen);
        $svg = $avatar->create($in['name'])->toSvg();

        return ok([
            'initials' => $avatar->getInitial(),
            'captured_args' => $captured,
            'svg_contains_cust' => str_contains($svg, '>CUST</text>'),
        ]);
    }

    $gen = new DefaultGenerator();
    try {
        $res = $gen->make($in['name'], $in['length'], $in['uppercase'], $in['ascii'], $in['rtl']);

        return ok($res);
    } catch (Throwable $e) {
        return err($e);
    }
}

function buildAvatarFromProfile(array $in, string $vendorAvatar, string $openSansPath): Avatar
{
    $profile = $in['profile'] ?? 'standalone';
    if ($profile === 'laravel_config') {
        $cfg = loadLaravelConfig($vendorAvatar);
    } elseif ($profile === 'custom') {
        $cfg = $in['config'] ?? [];
    } else {
        $cfg = [];
    }

    return new Avatar($cfg);
}

function applyAvatarOp(Avatar $avatar, array $op, string $openSansPath): mixed
{
    return match ($op['op']) {
        'create' => $avatar->create($op['name']),
        'create_bytes_base64' => $avatar->create(base64_decode($op['bytes'], true)),
        'setBackground' => $avatar->setBackground($op['color']),
        'setForeground' => $avatar->setForeground($op['color']),
        'setDimension' => array_key_exists('height', $op)
            ? $avatar->setDimension($op['width'], $op['height'])
            : $avatar->setDimension($op['width']),
        'setResponsive' => $avatar->setResponsive($op['responsive']),
        'setFontSize' => $avatar->setFontSize($op['size']),
        'setFontFamily' => $avatar->setFontFamily($op['family']),
        'setBorder' => array_key_exists('radius', $op)
            ? $avatar->setBorder($op['size'], $op['color'], $op['radius'])
            : $avatar->setBorder($op['size'], $op['color']),
        'setBorderRadius' => $avatar->setBorderRadius($op['radius']),
        'setShape' => $avatar->setShape($op['shape']),
        'setChars' => $avatar->setChars($op['chars']),
        'setFont' => $avatar->setFont($op['path'] === '$OPENSANS' ? $openSansPath : $op['path']),
        'setTheme' => $avatar->setTheme($op['theme']),
        'addTheme' => $avatar->addTheme($op['name'], $op['theme']),
        'applyTheme' => $avatar->applyTheme($op['theme']),
        'toSvg' => $avatar->toSvg(),
        default => throw new InvalidArgumentException("Unknown avatar op: {$op['op']}"),
    };
}

function runSelectionCase(array $case, string $vendorAvatar, string $openSansPath): array
{
    $in = $case['input'];
    $avatar = buildAvatarFromProfile($in, $vendorAvatar, $openSansPath);
    $snapshots = [];
    foreach ($in['ops'] as $op) {
        if ($op['op'] === 'snapshot') {
            $snapshots[$op['label']] = snapshotAvatar($avatar);
        } elseif ($op['op'] === 'check_membership') {
            $bgOk = in_array($avatar->getBackground(), $in['config']['backgrounds'], true);
            $fgOk = in_array($avatar->getForeground(), $in['config']['foregrounds'], true);

            return ok([
                'background_in_palette' => $bgOk,
                'foreground_in_palette' => $fgOk,
                'shape' => $avatar->getShape(),
            ]);
        } else {
            applyAvatarOp($avatar, $op, $openSansPath);
        }
    }

    if ($snapshots !== []) {
        return ok($snapshots);
    }

    return ok(snapshotAvatar($avatar));
}

function runSvgCase(array $case, string $vendorAvatar, string $openSansPath): array
{
    $in = $case['input'];
    $avatar = buildAvatarFromProfile($in, $vendorAvatar, $openSansPath);

    foreach ($in['ops'] as $op) {
        if ($op['op'] === 'svg_float_sweep') {
            $results = [];
            foreach ($op['values'] as $val) {
                $avatar->setFontSize((float) $val);
                $results[] = ['font_size' => $val, 'svg' => $avatar->toSvg()];
            }
            // IEEE-754 negative zero, which JSON cannot carry unambiguously
            $avatar->setFontSize(-0.0);
            $results[] = ['font_size' => '-0.0', 'svg' => $avatar->toSvg()];

            return ok($results);
        }
        if ($op['op'] === 'svg_malformed_utf8_sweep') {
            $results = [];
            foreach ($op['hex_inputs'] as $hex) {
                $raw = hex2bin($hex);
                $avatar2 = new Avatar();
                $avatar2->setGenerator(new class($raw) implements GeneratorInterface {
                    public function __construct(private string $raw) {}

                    public function make(?string $name, int $length, bool $uppercase, bool $ascii, bool $rtl): string
                    {
                        return $this->raw;
                    }
                });
                $svg = $avatar2->create('x')
                    ->setBackground('#111111')
                    ->setForeground('#ffffff')
                    ->toSvg();
                $results[$hex] = [
                    'svg' => $svg,
                    'fffd_count' => substr_count($svg, "\u{FFFD}"),
                ];
            }

            return ok($results);
        }
        applyAvatarOp($avatar, $op, $openSansPath);
    }

    $svg = $avatar->toSvg();
    if (! mb_check_encoding($svg, 'UTF-8')) {
        return ok(['encoding' => 'base64', 'bytes' => base64_encode($svg)]);
    }

    return ok($svg);
}

function runGravatarCase(array $case): array
{
    $in = $case['input'];
    $avatar = new Avatar();
    $avatar->create($in['name']);
    // Bypass setDimension's falsy height check so width=0 or negative width can be set faithfully
    $ref = new ReflectionProperty(Avatar::class, 'width');
    $ref->setValue($avatar, $in['width']);

    $url = $in['params'] === null ? $avatar->toGravatar() : $avatar->toGravatar($in['params']);

    return ok($url);
}

function runRasterCase(array $case, string $openSansPath, string $rasterRefDir): array
{
    $in = $case['input'];
    $op = $in['op'];

    if ($op === 'render') {
        $avatar = new Avatar([
            'driver' => 'gd',
            'fonts' => [$openSansPath],
            'width' => $in['width'],
            'height' => $in['height'],
            'fontSize' => $in['fontSize'],
            'shape' => $in['shape'],
            'backgrounds' => [$in['background']],
            'foregrounds' => [$in['foreground']],
            'border' => [
                'size' => $in['border']['size'],
                'color' => $in['border']['color'],
                'radius' => 0,
            ],
        ]);
        $avatar->create($in['name']);
        $avatar->setFont($openSansPath);

        try {
            $img = $avatar->getImageObject();
            $pngBytes = (string) $img->encodeUsingFormat(\Intervention\Image\Format::PNG);
            $meta = inspectImageBytes($pngBytes, $in['border']['size']);
            $meta['initials'] = $avatar->getInitial();
            if (isset($in['ref_png'])) {
                file_put_contents($rasterRefDir . '/' . $in['ref_png'], $pngBytes);
                $meta['ref_png'] = 'raster_ref/' . $in['ref_png'];
            }

            return ok($meta);
        } catch (Throwable $e) {
            return err($e);
        }
    }

    if ($op === 'base64_and_tostring') {
        $avatar = new Avatar([
            'driver' => 'gd',
            'fonts' => [$openSansPath],
            'backgrounds' => ['#2196F3'],
            'foregrounds' => ['#FFFFFF'],
        ]);
        $avatar->create($in['name'])->setDimension($in['width'], $in['height'])->setFont($openSansPath);
        $b64 = $avatar->toBase64();
        $str = (string) $avatar;
        $prefix = 'data:image/png;base64,';
        $decoded = base64_decode(substr($b64, strlen($prefix)), true);
        $meta = inspectImageBytes($decoded, 1);

        return ok([
            'starts_with_png_prefix' => str_starts_with($b64, $prefix),
            'to_string_equals_to_base64' => ($b64 === $str),
            'image' => $meta,
        ]);
    }

    if ($op === 'save_formats') {
        $tmp = makeTempDir('avatar_save');
        try {
            $avatar = new Avatar([
                'driver' => 'gd',
                'fonts' => [$openSansPath],
                'backgrounds' => ['#4CAF50'],
                'foregrounds' => ['#FFFFFF'],
            ]);
            $avatar->create($in['name'])->setDimension($in['width'], $in['height'])->setFont($openSansPath);
            $out = [];
            foreach ($in['formats'] as $fmt) {
                $path = $tmp . '/out.' . $fmt['ext'];
                $avatar->save($path, $fmt['quality']);
                $bytes = (string) file_get_contents($path);
                $out[$fmt['ext']] = inspectImageBytes($bytes, 1);
            }

            return ok($out);
        } finally {
            removeDir($tmp);
        }
    }

    if ($op === 'cache_scenario_hit_miss') {
        $cache = new SpyCacheRepository();
        $avatar = new Avatar(['driver' => 'gd', 'fonts' => [$openSansPath]], $cache);
        $first = $avatar->create('Citra')->setDimension(16, 16)->toBase64();
        $second = $avatar->create('Citra')->setDimension(16, 16)->toBase64();

        return ok([
            'same_output' => ($first === $second),
            'starts_with_png_prefix' => str_starts_with($first, 'data:image/png;base64,'),
            'first_call_put_count' => count(array_filter($cache->log, static fn ($e) => $e['op'] === 'put')),
            'default_ttl' => $cache->log[1]['ttl'] ?? null,
            'second_call_hit' => $cache->log[2]['hit'] ?? false,
            'stored_type' => $cache->log[1]['value_type'] ?? null,
        ]);
    }

    if ($op === 'cache_scenario_distinct_keys') {
        $cache = new SpyCacheRepository();
        $avatar = new Avatar(['driver' => 'gd', 'fonts' => [$openSansPath]], $cache);
        $avatar->create('Citra')->setDimension(16, 16)->toBase64();
        $avatar->create('Rama')->setDimension(16, 16)->toBase64();
        $gets = array_values(array_filter($cache->log, static fn ($e) => $e['op'] === 'get'));

        return ok([
            'get_count' => count($gets),
            'keys_distinct' => ($gets[0]['key'] !== $gets[1]['key']),
            'prefix_matches' => str_starts_with($gets[0]['key'], 'avatar_') && str_starts_with($gets[1]['key'], 'avatar_'),
        ]);
    }

    if ($op === 'cache_scenario_incomplete_class') {
        $cache = new SpyCacheRepository();
        $avatar = new Avatar(['driver' => 'gd', 'fonts' => [$openSansPath]], $cache);
        $avatar->create('Citra')->setDimension(16, 16);
        // Compute exact key via reflection
        $buildInit = new ReflectionMethod(Avatar::class, 'buildInitial');
        $buildInit->invoke($avatar);
        $cacheKeyMethod = new ReflectionMethod(Avatar::class, 'cacheKey');
        $key = 'avatar_' . $cacheKeyMethod->invoke($avatar);

        $class = 'Intervention\\Image\\DataUri';
        $incomplete = unserialize('O:' . strlen($class) . ':"' . $class . '":0:{}', ['allowed_classes' => false]);
        $cache->put($key, $incomplete, 3600);
        $cache->log = [];

        $result = $avatar->toBase64();

        return ok([
            'regenerated_valid_png_data_uri' => str_starts_with($result, 'data:image/png;base64,'),
            'cache_put_called_after_recovery' => count(array_filter($cache->log, static fn ($e) => $e['op'] === 'put')) === 1,
            'cached_value_is_string' => is_string($cache->get($key)),
        ]);
    }

    if ($op === 'cache_scenario_disabled_and_duration') {
        // 1. Disabled
        $cache1 = new SpyCacheRepository();
        $a1 = new Avatar(['driver' => 'gd', 'fonts' => [$openSansPath], 'cache' => ['enabled' => false]], $cache1);
        $a1->create('Citra')->setDimension(16, 16)->toBase64();

        // 2. Duration = null -> PHP ?? 86400
        $cache2 = new SpyCacheRepository();
        $a2 = new Avatar(['driver' => 'gd', 'fonts' => [$openSansPath], 'cache' => ['enabled' => true, 'duration' => null, 'key_prefix' => 'pfx_']], $cache2);
        $a2->create('Citra')->setDimension(16, 16)->toBase64();

        // 3. Duration = 0
        $cache3 = new SpyCacheRepository();
        $a3 = new Avatar(['driver' => 'gd', 'fonts' => [$openSansPath], 'cache' => ['enabled' => true, 'duration' => 0]], $cache3);
        $a3->create('Citra')->setDimension(16, 16)->toBase64();

        return ok([
            'disabled_cache_ops' => count($cache1->log),
            'null_duration_effective_ttl' => $cache2->log[1]['ttl'] ?? null,
            'null_duration_key_prefix_used' => str_starts_with($cache2->log[0]['key'] ?? '', 'pfx_'),
            'zero_duration_put_ttl' => $cache3->log[1]['ttl'] ?? null,
            'zero_duration_subsequent_get_hit' => $cache3->get($cache3->log[0]['key']) !== null,
        ]);
    }

    throw new InvalidArgumentException("Unknown raster op: {$op}");
}

function runHdCase(array $case, string $openSansPath): array
{
    $op = $case['input']['op'];
    $tmp = makeTempDir('avatar_hd');

    $app = new Container();
    $diskMgr = new SimpleDiskManager($tmp . '/local');
    $cacheRepo = new SpyCacheRepository();
    $app->instance('filesystem', $diskMgr);
    $app->instance('cache', $cacheRepo);
    IlluminateFacade::clearResolvedInstances();
    IlluminateFacade::setFacadeApplication($app);
    Storage::swap($diskMgr);
    Cache::swap($cacheRepo);

    try {
        if ($op === 'hd_defaults_and_setters') {
            $hd = new HDAvatarResponse([
                'hd' => ['enabled' => true, 'width' => 512, 'height' => 512, 'fontSize' => 192, 'quality' => ['png' => 95, 'jpg' => 90, 'webp' => 85]],
                'export' => ['path' => 'test-avatars'],
                'responsive_sizes' => ['small' => ['width' => 128, 'height' => 128, 'fontSize' => 48]],
            ]);
            $hd->createHD('John Doe');
            $beforeMode = [
                'width' => $hd->getAttribute('width'),
                'height' => $hd->getAttribute('height'),
                'fontSize' => $hd->getAttribute('fontSize'),
                'driver' => $hd->getAttribute('driver'),
                'hdEnabled' => $hd->getAttribute('hdEnabled'),
                'exportPath' => $hd->getAttribute('exportPath'),
            ];
            $hd->setHDMode(false)->setQuality('png', 80)->setResponsiveSize('custom', 384, 384, 144);
            $afterSetters = [
                'width_unchanged_after_setHDMode_false' => $hd->getAttribute('width'),
                'hdEnabled' => $hd->getAttribute('hdEnabled'),
                'png_quality' => $hd->getAttribute('hdConfig')['quality']['png'],
                'responsive_custom' => $hd->getAttribute('responsiveSizes')['custom'],
                'exported_files_empty' => $hd->getExportedFiles(),
            ];

            return ok(['before' => $beforeMode, 'after' => $afterSetters]);
        }

        if ($op === 'hd_forced_imagick_error') {
            $hd = new HDAvatarResponse(['driver' => 'gd', 'hd' => ['enabled' => true]]);
            $hd->createHD('John Doe');
            try {
                $hd->buildAvatar();

                return ok('built');
            } catch (Throwable $e) {
                return err($e, ['effective_driver' => $hd->getAttribute('driver')]);
            }
        }

        if ($op === 'hd_to_response_png') {
            $hd = new HDAvatarResponse(['driver' => 'gd', 'hd' => ['enabled' => false], 'fonts' => [$openSansPath]]);
            $hd->createHD('John Doe')->setDimension(32, 32);
            try {
                $hd->toResponse('png');

                return ok('returned_response');
            } catch (Throwable $e) {
                return err($e);
            }
        }

        if ($op === 'hd_to_response_invalid') {
            $hd = new HDAvatarResponse(['driver' => 'gd', 'hd' => ['enabled' => false], 'fonts' => [$openSansPath]]);
            $hd->createHD('John Doe')->setDimension(32, 32);
            try {
                $hd->toResponse('bmp');

                return ok('returned_response');
            } catch (Throwable $e) {
                return err($e);
            }
        }

        if ($op === 'hd_to_placeholder') {
            $hd = new HDAvatarResponse(['driver' => 'gd', 'hd' => ['enabled' => false], 'fonts' => [$openSansPath]]);
            $hd->createHD('John Doe')->setDimension(128, 128);
            try {
                $hd->toPlaceholder(32, 32);

                return ok('returned_placeholder');
            } catch (Throwable $e) {
                return err($e);
            }
        }

        if ($op === 'hd_export_png') {
            $hd = new HDAvatarResponse(['driver' => 'gd', 'hd' => ['enabled' => false], 'fonts' => [$openSansPath]]);
            $hd->createHD('John Doe')->setDimension(32, 32);
            try {
                $hd->export('png');

                return ok('exported');
            } catch (Throwable $e) {
                return err($e);
            }
        }

        if ($op === 'hd_export_responsive') {
            $hd = new HDAvatarResponse([
                'driver' => 'gd',
                'hd' => ['enabled' => false],
                'fonts' => [$openSansPath],
                'responsive_sizes' => ['small' => ['width' => 32, 'height' => 32, 'fontSize' => 12]],
            ]);
            $hd->createHD('John Doe');
            try {
                $hd->exportResponsive('png');

                return ok('exported');
            } catch (Throwable $e) {
                return err($e);
            }
        }

        if ($op === 'hd_cached_url_reuse') {
            $hd = new class([
                'driver' => 'gd',
                'hd' => ['enabled' => false],
                'fonts' => [$openSansPath],
                'export' => ['path' => 'avatars'],
                'responsive_sizes' => ['small' => ['width' => 64, 'height' => 64, 'fontSize' => 24]],
            ]) extends HDAvatarResponse {
                public array $exports = [];

                protected function exportTo(string $filepath, string $format, int $quality = 95): string
                {
                    Storage::put($filepath, 'fake-png');
                    $this->exports[] = $filepath;

                    return $filepath;
                }
            };
            $hd->createHD('Jane Doe')->setBackground('#112233')->setForeground('#ffffff');
            $first = $hd->getCachedUrl('png', 'small');
            $second = $hd->getCachedUrl('png', 'small');

            return ok([
                'export_count' => count($hd->exports),
                'urls_equal' => ($first === $second),
                'url_suffix' => '_small.png',
                'url_ends_with_suffix' => str_ends_with($first, '_small.png'),
                'filepath_has_no_timestamp' => (bool) preg_match('#^avatars/[0-9a-f]{8}_small\.png$#', $hd->exports[0]),
            ]);
        }

        if ($op === 'hd_content_hash_and_filename') {
            $hd = new HDAvatarResponse(['driver' => 'gd', 'hd' => ['enabled' => false], 'fonts' => [$openSansPath]]);
            $hd->createHD('Test User')->setBackground('#112233')->setForeground('#ffffff');
            $hashMethod = new ReflectionMethod(HDAvatarResponse::class, 'generateContentHash');
            $fileMethod = new ReflectionMethod(HDAvatarResponse::class, 'generateFilename');
            $h1 = $hashMethod->invoke($hd);
            $h2 = $hashMethod->invoke($hd);
            $hd->setBackground('#FF0000');
            $h3 = $hashMethod->invoke($hd);
            $fn = $fileMethod->invoke($hd, 'png', 'medium');

            return ok([
                'hash_length' => strlen($h1),
                'same_input_same_hash' => ($h1 === $h2),
                'different_bg_different_hash' => ($h1 !== $h3),
                'filename_matches_pattern' => (bool) preg_match('/^[0-9a-f]{8}_medium_\d+\.png$/', $fn),
            ]);
        }

        if ($op === 'hd_cleanup_and_stats') {
            $hd = new HDAvatarResponse(['driver' => 'gd', 'hd' => ['enabled' => false], 'export' => ['path' => 'avatars']]);
            Storage::makeDirectory('avatars');
            $oldPath = Storage::path('avatars/old.png');
            $newPath = Storage::path('avatars/new.png');
            file_put_contents($oldPath, str_repeat('a', 2048));
            file_put_contents($newPath, str_repeat('b', 1024));
            touch($oldPath, time() - (40 * 86400));
            touch($newPath, time() - (2 * 86400));

            $statsBefore = $hd->getStorageStats();
            $cleaned = $hd->cleanup(30);
            $statsAfter = $hd->getStorageStats();

            return ok([
                'before' => $statsBefore,
                'cleaned' => $cleaned,
                'after' => $statsAfter,
            ]);
        }

        if ($op === 'hd_batch_export') {
            $hd = new HDAvatarResponse([
                'driver' => 'gd',
                'hd' => ['enabled' => false],
                'fonts' => [$openSansPath],
                'responsive_sizes' => ['small' => ['width' => 32, 'height' => 32, 'fontSize' => 12]],
            ]);
            try {
                $hd->batchExport(['Alice', 'Bob'], 'png', 'small');

                return ok('exported');
            } catch (Throwable $e) {
                return err($e);
            }
        }

        if ($op === 'image_export_metadata') {
            $avatar = new class($openSansPath) extends Avatar {
                use ImageExport;

                public function __construct(string $font)
                {
                    parent::__construct(['width' => 256, 'height' => 256, 'fontSize' => 96, 'driver' => 'gd', 'fonts' => [$font]]);
                }
            };
            $defaultOpts = new ReflectionMethod($avatar, 'getDefaultExportOptions');
            $validate = new ReflectionMethod($avatar, 'validateExportFormat');
            $invalidErr = null;
            try {
                $validate->invoke($avatar, 'bmp');
            } catch (Throwable $e) {
                $invalidErr = ['class' => $e::class, 'message' => $e->getMessage()];
            }
            $avatar->setExportOptions(['quality' => 95])->setExportOptions(['compression' => 8]);

            return ok([
                'formats' => $avatar->getExportFormats(),
                'default_options' => [
                    'png' => $defaultOpts->invoke($avatar, 'png'),
                    'jpg' => $defaultOpts->invoke($avatar, 'jpg'),
                    'webp' => $defaultOpts->invoke($avatar, 'webp'),
                ],
                'invalid_format_error' => $invalidErr,
                'merged_export_options' => $avatar->getExportOptions(),
                'stats' => $avatar->getExportStats(),
            ]);
        }

        if ($op === 'image_export_sanitize_filename') {
            $avatar = new class extends Avatar {
                use ImageExport;
            };
            $m = new ReflectionMethod($avatar, 'sanitizeFilename');

            return ok([
                'unsafe_chars' => $m->invoke($avatar, 'file/name\\with:unsafe*chars?"<>|'),
                'multiple_underscores' => $m->invoke($avatar, 'file___with___multiple___underscores'),
                'leading_trailing_underscores' => $m->invoke($avatar, '___hello___'),
                'long_truncated_len' => strlen($m->invoke($avatar, str_repeat('a', 150))),
            ]);
        }

        if ($op === 'image_export_watermark_positions') {
            $avatar = new class extends Avatar {
                use ImageExport;

                public function __construct()
                {
                    parent::__construct(['width' => 256, 'height' => 256, 'driver' => 'gd']);
                }
            };
            $m = new ReflectionMethod($avatar, 'calculateWatermarkPosition');
            $out = [];
            foreach (['top-left', 'top-right', 'bottom-left', 'bottom-right', 'center', 'unknown'] as $pos) {
                $out[$pos] = $m->invoke($avatar, $pos, 'Test', 24);
            }

            return ok($out);
        }

        if ($op === 'image_export_write_then_error') {
            $avatar = new class($openSansPath) extends Avatar {
                use ImageExport;

                public function __construct(string $font)
                {
                    parent::__construct(['width' => 32, 'height' => 32, 'fontSize' => 14, 'driver' => 'gd', 'fonts' => [$font]]);
                }
            };
            $avatar->create('Jane Doe')->setFont($openSansPath);
            $target = $tmp . '/written.png';
            try {
                $avatar->exportImage($target, 'png');

                return ok(['file_exists' => is_file($target)]);
            } catch (Throwable $e) {
                return err($e, [
                    'file_written_before_error' => is_file($target),
                    'written_image' => is_file($target) ? inspectImageBytes((string) file_get_contents($target), 1) : null,
                ]);
            }
        }

        if ($op === 'image_export_sprite_sheet') {
            $avatar = new class($openSansPath) extends Avatar {
                use ImageExport;

                public function __construct(string $font)
                {
                    parent::__construct(['width' => 32, 'height' => 32, 'fontSize' => 14, 'driver' => 'gd', 'fonts' => [$font]]);
                }
            };
            $avatar->create('Sprite User')->setFont($openSansPath);
            $target = $tmp . '/sprite.png';
            $variations = [
                ['background' => '#ff0000', 'foreground' => '#ffffff', 'shape' => 'circle'],
                ['background' => '#00ff00', 'foreground' => '#000000', 'shape' => 'square'],
                ['background' => '#0000ff'], // carries over foreground & shape from variation 2
            ];
            $sprite = $avatar->exportSpriteSheet($variations, $target, 'png');
            $bytes = (string) file_get_contents($target);
            $info = getimagesizefromstring($bytes);

            return ok([
                'mime' => $info['mime'],
                'width' => $info[0],
                'height' => $info[1],
                'final_shape_after_carryover' => $avatar->getShape(),
                'final_foreground_after_carryover' => $avatar->getForeground(),
                'final_background' => $avatar->getBackground(),
            ]);
        }

        if ($op === 'storage_config_and_keys') {
            $diskMgr->addDisk('custom', $tmp . '/custom');
            $avatar = new class($openSansPath) extends Avatar {
                use StorageOptimization;

                public function __construct(string $font)
                {
                    parent::__construct(['width' => 128, 'height' => 128, 'driver' => 'gd', 'fonts' => [$font]]);
                }
            };
            $avatar->configureStorage('custom', 'my-avatars', 250)
                ->setCompressionEnabled(false)
                ->setMaxFileAge(14)
                ->create('John Doe')
                ->setBackground('#112233')
                ->setForeground('#ffffff');
            $fnMethod = new ReflectionMethod($avatar, 'generateOptimizedFilename');
            $keyMethod = new ReflectionMethod($avatar, 'generateCacheKey');
            $metricsKeyMethod = new ReflectionMethod($avatar, 'getMetricsCacheKey');

            $k1 = $keyMethod->invoke($avatar, 'John Doe', 'png', []);
            $avatar->setBackground('#445566');
            $k2 = $keyMethod->invoke($avatar, 'John Doe', 'png', []);

            return ok([
                'disk' => $avatar->getStorageDisk(),
                'directory' => $avatar->getStorageDirectory(),
                'max_storage_mb' => $avatar->getMaxStorageSize(),
                'max_age_days' => $avatar->getMaxFileAge(),
                'compression' => $avatar->getCompressionEnabled(),
                'optimized_filename_matches' => (bool) preg_match('/^John_Doe_[0-9a-f]{8}_\d{4}-\d{2}-\d{2}\.png$/', $fnMethod->invoke($avatar, 'John Doe', 'png')),
                'cache_key_prefix' => str_starts_with($k1, 'avatar_url_'),
                'cache_key_changes_with_bg' => ($k1 !== $k2),
                'metrics_cache_key' => $metricsKeyMethod->invoke($avatar),
            ]);
        }

        if ($op === 'storage_unlimited_quota') {
            $avatar = new class($openSansPath) extends Avatar {
                use StorageOptimization;

                public function __construct(string $font)
                {
                    parent::__construct(['width' => 64, 'height' => 64, 'driver' => 'gd', 'fonts' => [$font]]);
                }
            };
            $avatar->configureStorage('local', 'quota-test', 0);
            Storage::disk('local')->put('quota-test/a.png', str_repeat('a', 4096));
            Storage::disk('local')->put('quota-test/b.png', str_repeat('b', 4096));

            $check = new ReflectionMethod($avatar, 'checkStorageLimits');
            $cleanupLarge = new ReflectionMethod($avatar, 'cleanupLargeFiles');
            $rebuild = new ReflectionMethod($avatar, 'rebuildStorageMetrics');
            $check->invoke($avatar);
            $removed = $cleanupLarge->invoke($avatar);
            $rebuild->invoke($avatar);
            $stats = $avatar->getStorageStatistics();

            return ok([
                'removed_large_files' => $removed,
                'usage_percentage' => $stats['usage_percentage'],
                'storage_limit_mb' => $stats['storage_limit_mb'],
                'total_files' => $stats['total_files'],
            ]);
        }

        if ($op === 'storage_cleanup_all') {
            $avatar = new class($openSansPath) extends Avatar {
                use StorageOptimization;

                public function __construct(string $font)
                {
                    parent::__construct(['width' => 64, 'height' => 64, 'driver' => 'gd', 'fonts' => [$font]]);
                }
            };
            $avatar->configureStorage('local', 'clean-test', 1)->setMaxFileAge(10);
            $dir = Storage::disk('local')->path('clean-test');
            @mkdir($dir, 0o755, true);
            $now = Carbon::now()->timestamp;

            // 1. Old file (20 days old)
            file_put_contents($dir . '/old.png', 'old-content');
            touch($dir . '/old.png', $now - 20 * 86400);

            // 2. Duplicate pair (older kept, newer deleted)
            file_put_contents($dir . '/dup_older.png', 'same-bytes');
            touch($dir . '/dup_older.png', $now - 5 * 86400);
            file_put_contents($dir . '/dup_newer.png', 'same-bytes');
            touch($dir . '/dup_newer.png', $now - 1 * 86400);

            // 3. Oversized files (> 1 MB total so quota cleanup evicts largest first to <= 80%)
            file_put_contents($dir . '/huge.png', str_repeat('H', 700 * 1024));
            touch($dir . '/huge.png', $now - 2 * 86400);
            file_put_contents($dir . '/medium.png', str_repeat('M', 500 * 1024));
            touch($dir . '/medium.png', $now - 2 * 86400);

            $cleaned = $avatar->performCleanup();
            $remaining = Storage::disk('local')->allFiles('clean-test');
            sort($remaining);

            return ok([
                'old_files' => $cleaned['old_files'],
                'large_files' => $cleaned['large_files'],
                'duplicate_files' => $cleaned['duplicate_files'],
                'remaining_files' => $remaining,
            ]);
        }

        if ($op === 'storage_cached_or_generate') {
            $avatar = new class($openSansPath) extends Avatar {
                use StorageOptimization;

                public int $storeCalls = 0;

                public function __construct(string $font)
                {
                    parent::__construct(['width' => 64, 'height' => 64, 'driver' => 'gd', 'fonts' => [$font]]);
                }

                public function storeOptimized(string $name, string $format = 'png', array $options = []): string
                {
                    $this->storeCalls++;
                    $path = $this->storageDirectory . '/stored_' . $this->storeCalls . '.' . $format;
                    Storage::disk($this->storageDisk)->put($path, 'png-bytes');

                    return Storage::disk($this->storageDisk)->url($path);
                }
            };
            $avatar->configureStorage('local', 'cached-test', 100);
            $avatar->create('Jane Doe')->setBackground('#112233')->setForeground('#ffffff');
            $u1 = $avatar->getCachedOrGenerate('Jane Doe', 'png', []);
            $u2 = $avatar->getCachedOrGenerate('Jane Doe', 'png', []);
            // Delete stored file and verify regeneration
            Storage::disk('local')->delete('cached-test/stored_1.png');
            $u3 = $avatar->getCachedOrGenerate('Jane Doe', 'png', []);

            return ok([
                'first_and_second_equal' => ($u1 === $u2),
                'regenerated_after_delete' => ($u3 !== $u1),
                'total_store_calls' => $avatar->storeCalls,
            ]);
        }

        if ($op === 'hd_avatar_info_and_health') {
            $hd = new HDAvatar([
                'driver' => 'gd',
                'hd' => ['enabled' => false],
                'fonts' => [$openSansPath],
                'storage' => ['disk' => 'local', 'directory' => 'info-test', 'max_storage_mb' => 100, 'max_age_days' => 30, 'compression' => true],
            ]);
            $info = $hd->getAvatarInfo('Technical User');
            $health = $hd->healthCheck();

            return ok([
                'info_name' => $info['name'],
                'info_initials_before_render' => $info['initials'],
                'info_dimensions' => $info['dimensions'],
                'info_hash_length' => strlen($info['hash']),
                'health_status' => $health['status'],
                'health_checks' => $health['checks'],
                'health_warnings' => $health['warnings'],
            ]);
        }

        throw new InvalidArgumentException("Unknown hd op: {$op}");
    } finally {
        removeDir($tmp);
    }
}

$suites = ['config', 'initials', 'selection', 'svg', 'gravatar', 'raster', 'hd'];
$totalCases = 0;
$fileHashes = [];

foreach ($suites as $suite) {
    $caseFile = $casesDir . '/' . $suite . '.json';
    $data = json_decode((string) file_get_contents($caseFile), true, flags: JSON_THROW_ON_ERROR);
    $outCases = [];
    foreach ($data['cases'] as $case) {
        $expected = match ($suite) {
            'config' => runConfigCase($case, $vendorAvatar),
            'initials' => runInitialsCase($case),
            'selection' => runSelectionCase($case, $vendorAvatar, $openSansPath),
            'svg' => runSvgCase($case, $vendorAvatar, $openSansPath),
            'gravatar' => runGravatarCase($case),
            'raster' => runRasterCase($case, $openSansPath, $rasterRefDir),
            'hd' => runHdCase($case, $openSansPath),
        };
        $outCases[] = [
            'id' => $case['id'],
            'abilities' => $case['abilities'],
            'input' => $case['input'],
            'expected' => $expected,
        ];
        $totalCases++;
    }

    $fixture = [
        'format_version' => FORMAT_VERSION,
        'suite' => $suite,
        'generated_by' => $provenance,
        'cases' => $outCases,
    ];
    $json = json_encode($fixture, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n";
    $outPath = $outDir . '/' . $suite . '.json';
    file_put_contents($outPath, $json);
    $fileHashes[$suite . '.json'] = hash('sha256', $json);
}

// Hash raster_ref PNGs
$refFiles = glob($rasterRefDir . '/*.png') ?: [];
sort($refFiles);
foreach ($refFiles as $rf) {
    $rel = 'raster_ref/' . basename($rf);
    $fileHashes[$rel] = hash_file('sha256', $rf);
}
ksort($fileHashes);

$manifest = [
    'format_version' => FORMAT_VERSION,
    'generator' => 'conformance/php/generate.php',
    'php' => $provenance['php'],
    'precision' => $provenance['precision'],
    'locale' => $provenance['locale'],
    'timezone' => $provenance['timezone'],
    'packages' => $packages,
    'upstream' => [
        'package' => 'laravolt/avatar',
        'version' => '8.0.2',
        'commit' => '321bd18587224e50bed9d9964dfb1e0c47663ccf',
    ],
    'fonts' => [
        'OpenSans-Bold.ttf' => [
            'sha256' => hash_file('sha256', $openSansPath),
            'license' => 'Apache-2.0',
            'bundled_in_ports' => true,
        ],
        'rockwell.ttf' => [
            'sha256' => hash_file('sha256', $rockwellPath),
            'license' => 'Proprietary (Adobe/Monotype)',
            'bundled_in_ports' => false,
        ],
    ],
    'case_count' => $totalCases,
    'files' => $fileHashes,
];

file_put_contents(
    $outDir . '/manifest.json',
    json_encode($manifest, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n"
);

echo "Generated {$totalCases} PHP parity fixture cases across " . count($suites) . " suites.\n";
