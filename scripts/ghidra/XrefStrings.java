import ghidra.app.script.GhidraScript;
import ghidra.program.model.listing.Data;
import ghidra.program.model.listing.DataIterator;
import ghidra.program.model.symbol.Reference;

/**
 * Print every defined string that contains a case-insensitive needle, with the
 * address of each reference to it.
 *
 * Usage: `-postScript XrefStrings.java lair`. The engine's own field labels
 * (`NextHealthGainTick`, `LairId`, ...) are the fastest way into a structure.
 */
public class XrefStrings extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        String needle = args.length > 0 ? args[0].toLowerCase() : "";
        DataIterator it = currentProgram.getListing().getDefinedData(true);
        while (it.hasNext() && !monitor.isCancelled()) {
            Data d = it.next();
            Object value = d.getValue();
            if (!(value instanceof String)) {
                continue;
            }
            String s = value.toString();
            if (!s.toLowerCase().contains(needle)) {
                continue;
            }
            StringBuilder refs = new StringBuilder();
            for (Reference ref : getReferencesTo(d.getAddress())) {
                refs.append(" ").append(ref.getFromAddress());
            }
            println(d.getAddress() + "\t" + s.replace("\n", " ") + "\t" + refs);
        }
    }
}
