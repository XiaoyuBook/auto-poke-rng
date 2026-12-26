/** 动效时长倍率；系统要求减少动效时为 0。制作视频时由 `--motion-scale` 整体放慢。 */
export const motionScale = () => (matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : Number(getComputedStyle(document.documentElement).getPropertyValue('--motion-scale')) || 0);
