import React, { useEffect, useState } from 'react';
import { resolveThemeFontStack, resolveThemeFontWeight, resolveThemeTranslationFontStack } from '../../../utils/fontStacks';
import type { VisualizerSharedProps } from '../definition';
import VisualizerShell from '../VisualizerShell';

// src/components/visualizer/still/VisualizerStill.tsx
// Renders static lyrics inside the shared shell while leaving the background renderer unmounted.
const VisualizerStill: React.FC<VisualizerSharedProps> = ({
    currentLineIndex,
    lines,
    theme,
    subtitleTheme,
    lyricsFontScale = 1,
    subtitleFontScale = 1,
    hideTranslationSubtitle = false,
    isDaylight = false,
    showText = true,
    audioPower,
    audioBands,
    ...sharedProps
}) => {
    const [effectiveIndex, setEffectiveIndex] = useState(() => Math.max(0, currentLineIndex));

    useEffect(() => {
        if (currentLineIndex !== -1) {
            setEffectiveIndex(currentLineIndex);
        } else if (effectiveIndex >= lines.length) {
            setEffectiveIndex(0);
        }
    }, [currentLineIndex, effectiveIndex, lines.length]);

    const resolvedSubtitleTheme = subtitleTheme ?? theme;
    const isTransparent = Boolean(sharedProps.background?.transparent);
    const subMode = sharedProps.subtitleContentMode ?? 'translation';
    const showTrans = !hideTranslationSubtitle && (subMode === 'translation' || subMode === 'both');
    const showRoma = !hideTranslationSubtitle && (subMode === 'romanization' || subMode === 'both');

    return (
        <VisualizerShell
            theme={theme}
            audioPower={audioPower}
            audioBands={audioBands}
            sharedProps={{
                ...sharedProps,
                isDaylight,
            }}
            renderBackground={false}
            className="visualizer-still"
        >
            {!isTransparent && (
                <div
                    className={`absolute inset-0 z-0 pointer-events-none ${isDaylight ? 'opacity-30 mix-blend-multiply' : 'opacity-[0.65]'} bg-[radial-gradient(ellipse_at_center,transparent_0%,#000_100%)]`}
                />
            )}

            {showText && (
                <div className="absolute inset-0 z-0 flex flex-col items-center justify-center pointer-events-none px-6 sm:px-12 pb-12 gap-6 sm:gap-8">
                    {[-1, 0, 1].map((offset) => {
                        const lineIndex = effectiveIndex + offset;
                        const line = lines[lineIndex];
                        if (!line) {
                            return <div key={`empty-${offset}`} className="h-16" />;
                        }

                        const isCurrent = offset === 0;
                        const transText = showTrans ? line.translation?.trim() : '';
                        const romaText = showRoma ? line.romanization?.trim() : '';
                        return (
                            <div key={lineIndex} className="flex flex-col items-center w-full max-w-[92%]">
                                {line.fullText && (
                                    <div
                                        className={`drop-shadow-md text-center tracking-[0.02em] break-words ${isCurrent ? 'opacity-100 leading-tight' : 'opacity-30 leading-snug'}`}
                                        style={{
                                            color: theme.primaryColor,
                                            fontFamily: resolveThemeFontStack(theme),
                                            fontSize: isCurrent
                                                ? `clamp(${(1.5 * lyricsFontScale).toFixed(2)}rem, ${(4.4 * lyricsFontScale).toFixed(2)}vmin, ${(3.2 * lyricsFontScale).toFixed(2)}rem)`
                                                : `clamp(${(1.1 * lyricsFontScale).toFixed(2)}rem, ${(3.0 * lyricsFontScale).toFixed(2)}vmin, ${(2.1 * lyricsFontScale).toFixed(2)}rem)`,
                                            fontWeight: resolveThemeFontWeight(theme, isCurrent ? 700 : 600),
                                        }}
                                    >
                                        {line.fullText}
                                    </div>
                                )}
                                {transText && (
                                    <div
                                        className={`drop-shadow-sm text-center tracking-wide break-words ${isCurrent ? 'opacity-85 mt-2.5' : 'opacity-30 mt-1.5'}`}
                                        style={{
                                            color: resolvedSubtitleTheme.secondaryColor,
                                            fontFamily: resolveThemeTranslationFontStack(resolvedSubtitleTheme),
                                            fontSize: isCurrent
                                                ? `clamp(${(1.0 * subtitleFontScale).toFixed(2)}rem, ${(2.6 * subtitleFontScale).toFixed(2)}vmin, ${(1.75 * subtitleFontScale).toFixed(2)}rem)`
                                                : `clamp(${(0.85 * subtitleFontScale).toFixed(2)}rem, ${(2.0 * subtitleFontScale).toFixed(2)}vmin, ${(1.3 * subtitleFontScale).toFixed(2)}rem)`,
                                            fontWeight: resolveThemeFontWeight(resolvedSubtitleTheme, isCurrent ? 500 : 400),
                                        }}
                                    >
                                        {transText}
                                    </div>
                                )}
                                {romaText && romaText !== transText && (
                                    <div
                                        className={`drop-shadow-sm text-center tracking-wide break-words ${isCurrent ? 'opacity-75 mt-1.5' : 'opacity-25 mt-1'}`}
                                        style={{
                                            color: resolvedSubtitleTheme.secondaryColor,
                                            fontFamily: resolveThemeTranslationFontStack(resolvedSubtitleTheme),
                                            fontSize: isCurrent
                                                ? `clamp(${(0.9 * subtitleFontScale).toFixed(2)}rem, ${(2.2 * subtitleFontScale).toFixed(2)}vmin, ${(1.45 * subtitleFontScale).toFixed(2)}rem)`
                                                : `clamp(${(0.8 * subtitleFontScale).toFixed(2)}rem, ${(1.8 * subtitleFontScale).toFixed(2)}vmin, ${(1.15 * subtitleFontScale).toFixed(2)}rem)`,
                                            fontWeight: resolveThemeFontWeight(resolvedSubtitleTheme, 400),
                                        }}
                                    >
                                        {romaText}
                                    </div>
                                )}
                            </div>
                        );
                    })}
                </div>
            )}
        </VisualizerShell>
    );
};

export default VisualizerStill;
