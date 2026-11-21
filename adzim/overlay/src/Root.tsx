// Written by Adzim's studio tool for each render: it registers the one overlay being rendered.
import {Composition} from 'remotion';
const Empty = () => null;
export const Root = () => <Composition id="Empty" component={Empty} durationInFrames={1} fps={30} width={1080} height={1920} />;
