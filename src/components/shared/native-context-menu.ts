export function allowNativeContextMenu(event: Pick<Event, 'stopPropagation'>) {
  event.stopPropagation();
}
