// The 80 COCO object classes recognized by the AI providers (labels as sent
// by the server, in English), with their names, grouped for the settings.

import { t } from './i18n'

export interface ObjectGroup {
  name: string
  labels: string[]
}

const NAMES: Record<string, string> = {
  person: t('common.person'),
  bicycle: t('objects.bicycle'),
  car: t('objects.car'),
  motorcycle: t('objects.motorcycle'),
  airplane: t('objects.airplane'),
  bus: t('objects.bus'),
  train: t('objects.train'),
  truck: t('objects.truck'),
  boat: t('objects.boat'),
  'traffic light': t('objects.trafficLight'),
  'fire hydrant': t('objects.fireHydrant'),
  'stop sign': t('objects.stopSign'),
  'parking meter': t('objects.parkingMeter'),
  bench: t('objects.bench'),
  bird: t('objects.bird'),
  cat: t('objects.cat'),
  dog: t('objects.dog'),
  horse: t('objects.horse'),
  sheep: t('objects.sheep'),
  cow: t('objects.cow'),
  elephant: t('objects.elephant'),
  bear: t('objects.bear'),
  zebra: t('objects.zebra'),
  giraffe: t('objects.giraffe'),
  backpack: t('objects.backpack'),
  umbrella: t('objects.umbrella'),
  handbag: t('objects.handbag'),
  tie: t('objects.tie'),
  suitcase: t('objects.suitcase'),
  frisbee: t('objects.frisbee'),
  skis: t('objects.skis'),
  snowboard: t('objects.snowboard'),
  'sports ball': t('objects.sportsBall'),
  kite: t('objects.kite'),
  'baseball bat': t('objects.baseballBat'),
  'baseball glove': t('objects.baseballGlove'),
  skateboard: t('objects.skateboard'),
  surfboard: t('objects.surfboard'),
  'tennis racket': t('objects.tennisRacket'),
  bottle: t('objects.bottle'),
  'wine glass': t('objects.wineGlass'),
  cup: t('objects.cup'),
  fork: t('objects.fork'),
  knife: t('objects.knife'),
  spoon: t('objects.spoon'),
  bowl: t('objects.bowl'),
  banana: t('objects.banana'),
  apple: t('objects.apple'),
  sandwich: t('objects.sandwich'),
  orange: t('objects.orange'),
  broccoli: t('objects.broccoli'),
  carrot: t('objects.carrot'),
  'hot dog': t('objects.hotDog'),
  pizza: t('objects.pizza'),
  donut: t('objects.donut'),
  cake: t('objects.cake'),
  chair: t('objects.chair'),
  couch: t('objects.couch'),
  'potted plant': t('objects.pottedPlant'),
  bed: t('objects.bed'),
  'dining table': t('objects.diningTable'),
  toilet: t('objects.toilet'),
  tv: t('objects.tv'),
  laptop: t('objects.laptop'),
  mouse: t('objects.mouse'),
  remote: t('objects.remote'),
  keyboard: t('objects.keyboard'),
  'cell phone': t('objects.cellPhone'),
  microwave: t('objects.microwave'),
  oven: t('objects.oven'),
  toaster: t('objects.toaster'),
  sink: t('objects.sink'),
  refrigerator: t('objects.refrigerator'),
  book: t('objects.book'),
  clock: t('objects.clock'),
  vase: t('objects.vase'),
  scissors: t('objects.scissors'),
  'teddy bear': t('objects.teddyBear'),
  'hair drier': t('objects.hairDrier'),
  toothbrush: t('objects.toothbrush'),
}

/** Groups shown first, then « Autres objets » for the rest. */
export const OBJECT_GROUPS: ObjectGroup[] = [
  { name: t('objects.people'), labels: ['person'] },
  { name: t('objects.vehicles'), labels: ['car', 'truck', 'bus', 'motorcycle', 'bicycle', 'boat', 'train', 'airplane'] },
  { name: t('objects.animals'), labels: ['dog', 'cat', 'bird', 'horse', 'sheep', 'cow', 'bear', 'elephant', 'zebra', 'giraffe'] },
  { name: t('objects.carriedObjects'), labels: ['backpack', 'handbag', 'suitcase', 'umbrella'] },
]

/** Every label, in model order. */
export const ALL_OBJECTS = Object.keys(NAMES)

/** Labels not in [`OBJECT_GROUPS`]. */
export const OTHER_OBJECTS = ALL_OBJECTS.filter((l) => !OBJECT_GROUPS.some((g) => g.labels.includes(l)))

/** Labels of what cameras detect themselves (ONVIF), not offered to the AI. */
const CAMERA_NAMES: Record<string, string> = {
  vehicle: t('eventCard.vehicle'),
  animal: t('eventCard.animal'),
  face: t('objects.face'),
  visitor: t('objects.visitor'),
  package: t('objects.package'),
}

/** Name of a label in the language in use (the label itself if unknown). */
export function objectLabel(label: string): string {
  return NAMES[label] ?? CAMERA_NAMES[label] ?? label
}

/** « (garée) » after a parked vehicle, agreeing with its name in French (« Voiture garée », « Camion garé »). */
export function parkedText(label: string): string {
  return label === 'car' || label === 'motorcycle' ? t('eventCard.parkedFeminine') : t('eventCard.parked')
}
