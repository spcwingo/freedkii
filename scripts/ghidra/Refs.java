import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.listing.Function;
import ghidra.program.model.symbol.Reference;

/**
 * Print every reference to each address or function entry given as a script
 * argument, naming the containing function of each referring site.
 *
 * This is how a table loader, a `Rooms.kwd` copier or a global is turned into
 * the list of code that consumes it.
 */
public class Refs extends GhidraScript {
    @Override
    public void run() throws Exception {
        for (String arg : getScriptArgs()) {
            Address addr = currentProgram.getAddressFactory().getDefaultAddressSpace().getAddress(arg);
            println("== refs to " + addr);
            for (Reference ref : getReferencesTo(addr)) {
                Address from = ref.getFromAddress();
                Function f = getFunctionContaining(from);
                println("  from " + from + " [" + ref.getReferenceType() + "] in "
                        + (f == null ? "(no function)" : f.getEntryPoint() + " " + f.getName()));
            }
        }
    }
}
