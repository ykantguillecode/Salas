# Menús y ventanas homogéneos

## Convención

**Menús**
- «…» si la acción abre un diálogo, una ventana o un selector de archivo («Acerca de Salas» es la excepción).
- Se muestra siempre el atajo, y una marca si la entrada es conmutable.
- Lo no aplicable se deshabilita, no se oculta (excepción: entradas cuyo texto necesita un dato, como «selección 10–40»).
- La misma acción lleva el mismo texto en todas partes (`Command::X.label()`).
- Contextuales: cabecera (nombre en negrita, datos en gris), separador, copiar, abrir o editar, analizar, crear. Lo destructivo en rojo al final de su grupo.
- Un clic en una acción cierra el menú. Con campos o casillas, solo se cierra al pulsar fuera.

**Ventanas**
- Modal si pide una decisión; flotante si se consulta mientras se trabaja.
- X y Esc cancelan; un clic fuera no cierra.
- Enter ejecuta la acción primaria, salvo con un control enfocado o un desplegable abierto (`window_frame::dialog_enter`).
- Pie con `layout::action_bar` o `dialog_action_bar`: primaria a la derecha del todo, «Cancelar» a su izquierda.
- Ventana solo informativa: sin pie.
- Ancho con `overlay::dialog_width(ctx, máximo)`.

## Tareas

Verificación: `nice cargo test -p salas-ui --no-fail-fast -j2 -- --test-threads=2` (deben pasar todos). `rustfmt --edition 2024` solo en lo editado; no regenerar snapshots.

1 a 3 (hechas): Enter en un solo sitio; `titlebar::item` única, menús de pestaña y MSA que no se cierran al escribir, resaltado en el menú de feature; pies y anchos de diálogo.

4. Menú contextual de features (`feature_menu.rs`, `menu`):
- `is_selection = feature.kind == "selection"`, `is_protein = sequence.kind == SeqKind::Protein`.
- «Eliminar feature»: `add_enabled(!is_selection, …)`, detrás de «Anotar salto ribosómico…», no al final (quedaría bajo el scroll y rompe `delete_menu_item_removes_the_feature_and_undo_restores_it`).
- En proteínas el primer elemento es «Copy sequence»/«Copiar secuencia»; complemento, complemento inverso y blastn deshabilitados.
- Quitar `if is_dna` del grupo de primers; `is_dna` como `enabled` en los dos «Añadir primer».
- Usar `Command::{CreateFeature, ScanCommonFeatures, OpenFeatureLibrary, OpenMutagenesis}.label()`.
- No reordenar el grupo de copiar (sale en el snapshot).
- Tests: `delete_is_disabled_for_a_selection`, `protein_menu_disables_nucleotide_actions`.

5. Un solo menú para secuencias de resultados (`sequencing_results_page.rs`, menús hacia `:1074`, `:1170`, `:1745`):
- `fn sequence_menu(ui: &mut Ui, name: &str, sequence: &str, selected: Option<(usize, usize)>, open_label: &str) -> Option<OpenSequenceRequest>`, extraído del de `:1745`.
- Orden: cabecera y pb, copiar secuencia, copiar selección, separador, abrir, abrir selección.
- Usarlo en los tres sitios (`selected = None` en el pareado); conservar el recorte seguro `get(lo..=hi)`.
- Textos «Open … in a new tab»/«Abrir … en una pestaña nueva», también en `open_consensus_label`.
- Test: `read_menu_copies_the_sequence`; siguen pasando `consensus_selection_opens_menu_and_returns_a_request` y el de «Copy sequence».

6. Remates:
- `commands.rs`: «Panel de features comunes»; mover `Cmd(ToggleCommonFeatures)` de `FEATURES_MENU` al grupo de paneles de `VIEW_MENU`.
- `fusion_dialog.rs`: lista en `ScrollArea::vertical().max_height(overlay::window_body_height(ctx, 560.0))`.
- `crispr_dialog.rs`: `max_height((overlay::dialog_height(ctx, 560.0) - 220.0).clamp(80.0, 300.0))`.
- Test: `common_features_panel_is_listed_with_the_other_panels`.

## Decidido
El menú Ver y los atajos siguen el orden de las pestañas: Enzimas (Ctrl+3), Features (Ctrl+4).
